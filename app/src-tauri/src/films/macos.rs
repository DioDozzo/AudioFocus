use super::{Film, How};
use crate::applescript::{ANSWER_WITHIN, log_no_answer, osascript, tell};
use crate::consent;
use crate::state::Told;
use std::time::Duration;

#[path = "system.rs"]
mod system;

pub fn pause(film: &Film, limit: Duration) -> Told {
    match film.how {
        How::AppleScript { pause, .. } => tell(film.id, pause, limit),
        // Not tried again: it only takes long if macOS itself does
        How::System if system::command(film.id, "pause") => Told::Done,
        How::System => Told::Failed,
    }
}

pub fn play(film: &Film) {
    match film.how {
        How::AppleScript { play, .. } => {
            tell(film.id, play, ANSWER_WITHIN);
        }
        How::System => {
            system::command(film.id, "play");
        }
    }
}

pub fn is_playing(film: &Film) -> Option<bool> {
    let How::AppleScript { playing: Some(playing), .. } = film.how else { return None };
    if !consent::may_ask(film.id) {
        log_no_answer(film.id, Some("macOS doesn't let AudioFocus ask it"));
        return None;
    }
    let out = osascript(&format!("tell application id \"{}\" to {playing}", film.id), ANSWER_WITHIN)?;
    let plays = match String::from_utf8_lossy(&out.stdout).trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };
    log_no_answer(film.id, plays.is_none().then(|| String::from_utf8_lossy(&out.stderr).trim().to_string()).as_deref());
    plays
}

pub fn is_running(film: &Film) -> bool {
    crate::sound_sources::app_pid(film.id).is_some()
}

/// The notification that macOS's own pause doesn't work anymore: once for each version of macOS.
pub fn tell_once(film: &Film) {
    let version = crate::log_file::macos_version();
    let told = crate::settings::settings_path().join("system-pause-told");
    if std::fs::read_to_string(&told).is_ok_and(|was| was.trim() == version) {
        return;
    }
    if let Err(e) = std::fs::write(&told, &version) {
        log!("{}: can't remember the notification: {e}", told.display());
    }
    let body = format!(
        "macOS {version} doesn't support {name} pause and play anymore. During voice messages and calls your film goes on playing; everything else works as before.",
        name = film.name
    );
    log!("notification: {body}");
    notify("AudioFocus", &body);
}

fn notify(title: &str, body: &str) {
    use std::ffi::{CString, c_char};
    unsafe extern "C" {
        fn af_notify(title: *const c_char, body: *const c_char) -> i32;
    }
    let (Ok(t), Ok(b)) = (CString::new(title), CString::new(body)) else { return };
    if unsafe { af_notify(t.as_ptr(), b.as_ptr()) } == 0 {
        // Not an installed app, e.g. `tauri dev`: macOS shows it as a notification of another app
        let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        crate::applescript::osascript(
            &format!("display notification \"{}\" with title \"{}\"", quote(body), quote(title)),
            crate::applescript::ANSWER_WITHIN,
        );
    }
}

/// For an app that can't say whether its film plays: real sound, not the zeros it goes on sending after a pause. If
/// we can't hear it, whether it keeps the screen on: TV does also while it's hidden, and stops 2 s after a pause
/// (measured on 23 Dec).
pub fn seems_to_play(film: &Film) -> bool {
    match crate::volume::silence(film.id) {
        Some(zeros) => zeros < ZEROS_OF_A_PAUSE,
        None => crate::sound_sources::keeps_screen_on(film.id),
    }
}

/// A film that plays never sent only zeros, not even for a moment (measured on 12 Dec).
const ZEROS_OF_A_PAUSE: f64 = 0.5;
