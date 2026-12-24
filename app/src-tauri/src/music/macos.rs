use super::Player;
use std::ffi::{CStr, c_char};
use std::io::{BufRead, BufReader};
use crate::applescript::{ANSWER_WITHIN, log_no_answer, osascript, ran, tell};
use crate::consent;
use crate::state::Told;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

impl Player {
    fn process(self) -> &'static str {
        match self {
            Player::Spotify => "Spotify",
            Player::AppleMusic => "Music",
        }
    }
}

/// True while a fade is running. A second one would take the half-raised volume for the full one.
static FADING: AtomicBool = AtomicBool::new(false);

/// Resume with a fade in. Returns as soon as the music plays: the volume goes up on its own.
/// False if the fade didn't start, so the caller can resume normally.
pub fn fade_in(player: Player) -> bool {
    if FADING.swap(true, Ordering::SeqCst) {
        return false;
    }
    let mut script = Command::new("osascript");
    script.arg("-e").arg(include_str!("fade_in.applescript").replace("APP_ID", player.bundle_id()));
    let faded = fade(script, ANSWER_WITHIN, move |volume| put_back(player, volume), || FADING.store(false, Ordering::SeqCst));
    match &faded {
        Ok(()) => log!("{player:?} resumed, fading in"),
        Err(why) => log!("{player:?} fade in failed: {why}"),
    }
    faded.is_ok()
}

/// Runs the script until the music plays. If it takes longer than `limit` the script is closed, and `put_back`
/// gets the volume it had found. `over`: after all of it.
fn fade(mut script: Command, limit: Duration, put_back: impl FnOnce(i32) + Send + 'static, over: impl FnOnce() + Send + 'static) -> Result<(), String> {
    // AppleScript's `log` writes in stderr
    let mut child = match script.stdout(Stdio::null()).stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => {
            over();
            return Err(format!("osascript error: {e}"));
        }
    };
    let stderr = child.stderr.take().map(BufReader::new);
    let (tx, lines) = channel();
    std::thread::spawn(move || {
        // Read until the script ends: it stops if nobody does
        for line in stderr.into_iter().flat_map(BufRead::lines).map_while(Result::ok) {
            let _ = tx.send(line);
        }
    });
    let deadline = Instant::now() + limit;
    let (mut volume, mut closed) = (None, false);
    let result = loop {
        match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(line) if line.trim() == "playing" => break Ok(()),
            Ok(line) => match line.strip_prefix("volume ") {
                Some(found) => volume = found.trim().parse().ok(),
                None => break Err(line),
            },
            Err(RecvTimeoutError::Disconnected) => break Err("it ended without playing".into()),
            Err(RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                closed = true;
                break Err(format!("no answer after {limit:?}"));
            }
        }
    };
    std::thread::spawn(move || {
        let _ = child.wait();
        if closed && let Some(volume) = volume {
            put_back(volume);
        }
        over(); // only now: a fade that starts from zero would take it for the full volume
    });
    result
}

/// The fade was closed after it had put the volume at zero: the app gets it back as soon as it answers.
fn put_back(player: Player, volume: i32) {
    // Only from zero, so not over one you chose meanwhile. Spotify often keeps one less than asked: see fade_in.applescript
    let script = format!(
        r#"tell application id "{}"
            if sound volume > 1 then return
            set sound volume to {volume}
            delay 0.2
            if sound volume < {volume} then set sound volume to {volume} + 1
        end tell"#,
        player.bundle_id()
    );
    while is_running(player) {
        let told = ran(osascript(&script, Duration::from_secs(30)));
        log!("{player:?}: volume back to {volume}: {told:?}");
        if told != Told::NoAnswer {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

pub fn pause(player: Player, limit: Duration) -> Told {
    tell(player.bundle_id(), "pause", limit)
}
pub fn resume(player: Player) {
    tell(player.bundle_id(), "play", ANSWER_WITHIN);
}

/// Quick check without osascript, so an app that is closed (or not installed) costs nothing.
pub fn is_running(player: Player) -> bool {
    Command::new("pgrep")
        .args(["-x", player.process()])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn is_playing(player: Player) -> bool {
    if !is_running(player) {
        return false;
    }
    let id = player.bundle_id();
    if !consent::may_ask(id) {
        log_no_answer(id, Some("macOS doesn't let AudioFocus ask it"));
        return sending_sound(player);
    }
    let started = Instant::now();
    let output = osascript(
        &format!(
            r#"
            if application id "{id}" is running then
                tell application id "{id}" to return player state is playing
            else
                return false
            end if
            "#
        ),
        ANSWER_WITHIN,
    );
    let said = output.as_ref().and_then(|out| answer(out.status.success(), &String::from_utf8_lossy(&out.stdout)));
    let took = started.elapsed();
    let why = said.is_none().then(|| {
        output.map_or(format!("no answer after {ANSWER_WITHIN:?}"), |out| String::from_utf8_lossy(&out.stderr).trim().to_string())
    });
    log_no_answer(id, why.as_deref());
    if took > Duration::from_secs(1) {
        log!("{player:?}: asking if it plays took {took:.1?}");
    }
    playing(said, || sending_sound(player))
}

/// What osascript said: None if it didn't answer, e.g. "AppleEvent timed out".
fn answer(success: bool, stdout: &str) -> Option<bool> {
    match stdout.trim() {
        "true" if success => Some(true),
        "false" if success => Some(false),
        _ => None,
    }
}

/// No answer is not a "no": then what the app sends tells. Not always: its sound goes on for 2 s after a
/// pause (measured on 23 Nov).
fn playing(answer: Option<bool>, sending_sound: impl FnOnce() -> bool) -> bool {
    answer.unwrap_or_else(sending_sound)
}

fn sending_sound(player: Player) -> bool {
    crate::sound_sources::programs_using_audio()
        .iter()
        .any(|(program, _)| crate::apps::same_app(player.bundle_id(), program))
}

/// Both apps announce every change by themselves.
pub fn listen() {
    unsafe extern "C" {
        fn af_listen_to_music(callback: extern "C" fn(*const c_char, i32));
    }
    extern "C" fn heard(bundle_id: *const c_char, playing: i32) {
        let id = unsafe { CStr::from_ptr(bundle_id) }.to_string_lossy();
        if let Some(&player) = super::PLAYERS.iter().find(|p| p.bundle_id() == id) {
            super::announced(player, playing != 0);
        }
    }
    unsafe { af_listen_to_music(heard) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `fade` says, and the volume it puts back, with a script that does `steps`.
    fn fade_with(steps: &str) -> (bool, Option<i32>) {
        let mut script = Command::new("sh");
        script.arg("-c").arg(steps);
        let (volume, put_back) = channel();
        let (over, ended) = channel();
        let faded = fade(script, Duration::from_millis(400), move |v| volume.send(v).unwrap(), move || over.send(()).unwrap());
        ended.recv_timeout(Duration::from_secs(5)).expect("another fade may start");
        (faded.is_ok(), put_back.try_recv().ok())
    }

    #[test]
    fn a_fade_closed_halfway_gives_the_volume_back() {
        assert_eq!(fade_with("echo volume 60 >&2; exec sleep 5"), (false, Some(60)), "stuck after putting it at zero");
        assert_eq!(fade_with("exec sleep 5"), (false, None), "stuck before");
        assert_eq!(fade_with("echo volume 60 >&2; echo playing >&2; sleep 0.6"), (true, None), "it does it by itself");
        assert_eq!(fade_with("echo 'not allowed (-1743)' >&2"), (false, None));
    }

    #[test]
    fn an_app_that_does_not_answer_is_not_waited_for() {
        let started = Instant::now();
        assert!(osascript("delay 10", Duration::from_secs(1)).is_none(), "like an app that never answers");
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
        let out = osascript("return true", ANSWER_WITHIN).expect("a quick answer");
        assert_eq!(answer(out.status.success(), &String::from_utf8_lossy(&out.stdout)), Some(true));
        assert!(ANSWER_WITHIN <= Duration::from_secs(5));
    }

    #[test]
    fn no_answer_is_not_a_no() {
        assert_eq!(answer(true, "true\n"), Some(true));
        assert_eq!(answer(true, "false\n"), Some(false));
        assert_eq!(answer(false, ""), None, "AppleEvent timed out (-1712)");
        assert_eq!(answer(true, ""), None);
    }

    #[test]
    fn without_an_answer_its_sound_tells() {
        assert!(playing(None, || true));
        assert!(!playing(None, || false));
        assert!(!playing(Some(false), || true), "the answer comes first: its sound lasts 2 s after a pause");
    }
}
