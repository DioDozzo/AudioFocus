// The media players of Windows: the ones its own media controls show. Each app has its own, so we follow and
// command one app without touching the others. They answer in a few ms, also minimized or behind other windows,
// and never come to the front; Spotify takes 0.3 s to pause, because it fades out (measured in guide 06).
pub use crate::media_rules::Kind;
use crate::media_rules::{self, Change, Now, Opened, Seen, Status, Unknown, app_of, changes, playing};
use crate::state::Told;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use windows::Foundation::{AsyncStatus, EventRegistrationToken, IAsyncOperation, TypedEventHandler};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Player, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Media::MediaPlaybackType;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{Result, RuntimeType};

/// The players of our apps, as of the last look.
static PLAYERS: Mutex<Vec<(&'static str, Player)>> = Mutex::new(Vec::new());
static NOW: Mutex<Now> = Mutex::new(Now::new());
static OPENED: Mutex<Opened> = Mutex::new(Opened::new());

/// An app that doesn't answer isn't waited for longer than this.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// And than this to do what it said it would.
const DONE_WITHIN: Duration = Duration::from_secs(2);

/// Windows tells every change at once: we look again by ourselves only to be safe.
const LOOK_EVERY: Duration = Duration::from_secs(5);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(30);
/// While an app opens we wait for its sound, which doesn't wake us.
const LOOK_WHILE_OPENING: Duration = Duration::from_millis(100);

/// Follows our apps from now on. `changed` runs on a thread of its own: what already plays comes first.
pub fn listen(changed: impl Fn(Change) + Send + 'static) {
    std::thread::spawn(move || {
        // It stays for the whole life of AudioFocus: the other threads ask Windows through it too
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            return log!("players: Windows doesn't let us start: {e}");
        }
        let mut last_error = String::new();
        loop {
            if let Err(e) = follow(&changed) {
                let e = e.to_string();
                if e != last_error {
                    log!("players: {e}");
                    last_error = e;
                }
            }
            std::thread::sleep(TRY_AGAIN_AFTER);
        }
    });
}

enum Woken {
    /// An app opened or closed its player
    Players,
    /// One of them started, stopped or changed song
    State,
}

fn follow(changed: &impl Fn(Change)) -> Result<()> {
    let manager = wait(&Manager::RequestAsync()?, ANSWER_WITHIN)?;
    let (tx, woken) = channel();
    let tell = tx.clone();
    manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tell.send(Woken::Players);
        Ok(())
    }))?;
    let mut followed: Vec<(Player, EventRegistrationToken)> = Vec::new();
    let mut unknown = Unknown::default();
    let mut players_changed = true;
    let mut first = true;
    loop {
        if players_changed {
            for (player, token) in followed.drain(..) {
                let _ = player.RemovePlaybackInfoChanged(token);
            }
            let players = our_players(&manager, &mut unknown)?;
            followed = players.iter().filter_map(|(_, player)| Some((player.clone(), wake_on_change(player, &tx).ok()?))).collect();
            let apps: Vec<_> = players.iter().map(|(app, _)| *app).collect();
            OPENED.lock().unwrap().now(&apps, first, Instant::now());
            *PLAYERS.lock().unwrap() = players;
            first = false;
        }
        look(changed);
        let opening = OPENED.lock().unwrap().any_opening(Instant::now());
        players_changed = match woken.recv_timeout(if opening { LOOK_WHILE_OPENING } else { LOOK_EVERY }) {
            // Many come together: one look is enough for all
            Ok(first) => std::iter::once(first).chain(woken.try_iter()).any(|why| matches!(why, Woken::Players)),
            Err(_) => !opening,
        };
    }
}

fn wake_on_change(player: &Player, tx: &Sender<Woken>) -> Result<EventRegistrationToken> {
    let tell = tx.clone();
    player.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tell.send(Woken::State);
        Ok(())
    }))
}

fn our_players(manager: &Manager, unknown: &mut Unknown) -> Result<Vec<(&'static str, Player)>> {
    let all = manager.GetSessions()?;
    let players = (0..all.Size()?).filter_map(|i| all.GetAt(i).ok());
    let ours = players.filter_map(|player| {
        let name = player.SourceAppUserModelId().ok()?.to_string();
        if unknown.is_new(&name) {
            log!("players: \"{name}\" isn't an app we follow");
        }
        Some((app_of(&name)?, player))
    });
    Ok(ours.collect())
}

fn look(changed: &impl Fn(Change)) {
    // Not kept locked while the apps answer: the ears ask ten times a second which players are open
    let players = PLAYERS.lock().unwrap().clone();
    let seen: Vec<Seen> = players.iter().map(|(app, player)| seen(app, player)).collect();
    let new = {
        let mut now = NOW.lock().unwrap();
        let next = playing(&now, &seen);
        let new = changes(&now, &next);
        *now = next;
        new
    };
    for change in new {
        changed(change);
    }
}

/// A player that doesn't answer belongs to an app that is closing.
fn seen(app: &'static str, player: &Player) -> Seen {
    let info = player.GetPlaybackInfo();
    let status = match info.as_ref().ok().and_then(|info| info.PlaybackStatus().ok()) {
        Some(PlaybackStatus::Playing) => Status::Playing,
        Some(PlaybackStatus::Changing | PlaybackStatus::Opened) => Status::Changing,
        _ => Status::Silent,
    };
    let opening = status == Status::Playing && OPENED.lock().unwrap().is_opening(app, Instant::now());
    let status = media_rules::believed(status, opening, opening && crate::sound_sources::app_pid(app).is_some());
    let kind = info.and_then(|info| info.PlaybackType()?.Value());
    Seen { app, status, kind: media_rules::kind(app, kind == Ok(MediaPlaybackType::Video)) }
}

/// What this app plays, as of the last look: Windows tells every change at once.
pub fn plays_now(app: &str) -> Option<Kind> {
    NOW.lock().unwrap().get(app).copied()
}

/// What this app plays now, asked now.
pub fn plays(app: &str) -> Option<Kind> {
    let seen: Vec<Seen> = players_of(app).iter().map(|(app, player)| seen(app, player)).collect();
    playing(&NOW.lock().unwrap(), &seen).get(app).copied()
}

/// False if the app is closed, or never played since it opened.
pub fn is_open(app: &str) -> bool {
    !players_of(app).is_empty()
}

fn players_of(app: &str) -> Vec<(&'static str, Player)> {
    PLAYERS.lock().unwrap().iter().filter(|(id, _)| *id == app).cloned().collect()
}

/// `limit`: how long we wait for its answer.
pub fn pause(app: &str, limit: Duration) -> Told {
    command(app, "pause", limit, Player::TryPauseAsync, |status| status == Status::Silent)
}

/// True if it plays now.
pub fn play(app: &str) -> bool {
    command(app, "play", ANSWER_WITHIN, Player::TryPlayAsync, |status| status == Status::Playing) == Told::Done
}

fn command(
    app: &str,
    name: &str,
    limit: Duration,
    send: fn(&Player) -> Result<IAsyncOperation<bool>>,
    done: fn(Status) -> bool,
) -> Told {
    let mut players = players_of(app);
    // Of two, the one that plays: it's the one to pause, or the last one you used
    players.sort_by_key(|(app, player)| seen(app, player).status != Status::Playing);
    let Some((app, player)) = players.into_iter().next() else {
        log!("{app}: {name}: it's closed");
        return Told::Failed;
    };
    let started = Instant::now();
    let answer = send(&player).and_then(|answer| wait(&answer, limit));
    if !matches!(answer, Ok(true)) {
        let late = answer.as_ref().is_err_and(|e| e.code() == NO_ANSWER);
        let why = answer.map_or_else(|e| e.to_string(), |_| "it said no".into());
        log!("{app}: {name} failed after {:.1?}: {why}", started.elapsed());
        return if late { Told::NoAnswer } else { Told::Failed };
    }
    // It answers before it does it
    let answered = Instant::now();
    while !done(seen(app, &player).status) {
        if answered.elapsed() > DONE_WITHIN {
            log!("{app}: {name}: it said yes but nothing changed in {DONE_WITHIN:?}");
            return Told::NoAnswer; // it may still do it
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    log!("{app}: {name} ({:.1?})", started.elapsed());
    Told::Done
}

const NO_ANSWER: windows::core::HRESULT = windows::Win32::Foundation::E_ABORT;

/// `get()` of the library would wait forever for an app that doesn't answer.
fn wait<T: RuntimeType>(answer: &IAsyncOperation<T>, limit: Duration) -> Result<T> {
    let started = Instant::now();
    while answer.Status()? == AsyncStatus::Started {
        if started.elapsed() > limit {
            let _ = answer.Cancel();
            return Err(windows::core::Error::new(NO_ANSWER, format!("no answer after {limit:?}")));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    answer.GetResults()
}
