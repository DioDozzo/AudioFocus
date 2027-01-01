use crate::state::Told;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "windows")]
#[path = "windows.rs"]
mod platform;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Player {
    Spotify,
    AppleMusic,
    #[cfg(windows)]
    AmazonMusic,
    #[cfg(windows)]
    Deezer,
    #[cfg(windows)]
    Tidal,
}

impl Player {
    pub fn bundle_id(self) -> &'static str {
        match self {
            Player::Spotify if cfg!(windows) => "spotify.exe",
            Player::AppleMusic if cfg!(windows) => "applemusic.exe",
            Player::Spotify => "com.spotify.client",
            Player::AppleMusic => "com.apple.Music",
            #[cfg(windows)]
            Player::AmazonMusic => "amazon music.exe",
            #[cfg(windows)]
            Player::Deezer => "deezer.exe",
            #[cfg(windows)]
            Player::Tidal => "tidal.exe",
        }
    }
}

#[cfg(not(windows))]
pub const PLAYERS: &[Player] = &[Player::Spotify, Player::AppleMusic];
#[cfg(windows)]
pub const PLAYERS: &[Player] = &[Player::Spotify, Player::AppleMusic, Player::AmazonMusic, Player::Deezer, Player::Tidal];

impl Player {
    pub fn pause_within(self, limit: Duration) -> Told {
        let told = platform::pause(self, limit);
        self.answered(told == Told::Done, false);
        told
    }
    pub fn resume(self, fade_in: bool) {
        if !(fade_in && platform::fade_in(self)) {
            platform::resume(self);
        }
        // Asked only on Windows, where it takes no time: it may have said no
        let plays = !cfg!(windows) || self.ask();
        self.answered(plays, true);
    }
    /// After a command that didn't work it does what it did before.
    fn answered(self, worked: bool, plays: bool) -> bool {
        if worked {
            know(self, plays, Instant::now(), false);
        }
        worked
    }
    fn ask(self) -> bool {
        platform::is_playing(self)
    }
    /// False if the app was closed: resuming would open it again.
    pub fn is_running(self) -> bool {
        platform::is_running(self)
    }
}

pub fn any_playing() -> bool {
    PLAYERS.iter().any(|player| player.is_playing())
}

// --- What each music app is doing, from what it announces by itself ---

struct Known {
    playing: bool,
    at: Instant,
    /// It announced something at least once, so we can trust it to tell us the next change
    announces: bool,
}

static KNOWN: LazyLock<Mutex<HashMap<Player, Known>>> = LazyLock::new(Default::default);
static WATCHERS: Mutex<Vec<(Player, Sender<bool>)>> = Mutex::new(Vec::new());

/// Returns what we know now: an answer older than the last announcement changes nothing.
fn know(player: Player, playing: bool, at: Instant, announced: bool) -> bool {
    let mut known = KNOWN.lock().unwrap();
    let entry = known.entry(player).or_insert(Known { playing, at, announces: false });
    if announced || at > entry.at {
        entry.playing = playing;
        entry.at = at;
    }
    entry.announces |= announced;
    entry.playing
}

fn announces(player: Player) -> bool {
    KNOWN.lock().unwrap().get(&player).is_some_and(|k| k.announces)
}

/// A music app said it started or stopped.
fn announced(player: Player, playing: bool) {
    know(player, playing, Instant::now(), true);
    for (_, watcher) in WATCHERS.lock().unwrap().iter().filter(|(p, _)| *p == player) {
        let _ = watcher.send(playing);
    }
}

/// Call it on the main thread, before `watch`.
pub fn listen() {
    platform::listen();
}

/// How often we look at an app that never announced anything, and at one that does (only to be safe). Looking isn't
/// asking: see `worth_asking`.
const ASK_EVERY: Duration = Duration::from_secs(1);
const CHECK_EVERY: Duration = Duration::from_secs(10);

/// Asking on a Mac starts a program (osascript) and wakes up the music app: every second, for an app that stays
/// paused for days, it drains the battery. So we ask only if what we know doesn't match the sound it sends, or if it
/// plays and never announced anything: then only the answer tells at once that you paused it. `sends_sound`: None if
/// asking costs nothing.
fn worth_asking(plays: bool, announces: bool, sends_sound: Option<bool>) -> bool {
    sends_sound.is_none_or(|sends| sends != plays || (plays && !announces))
}

/// A stop followed so soon by a start isn't one, e.g. between two songs.
const BETWEEN_SONGS: Duration = Duration::from_millis(500);

pub struct Watcher {
    player: Player,
    announcements: Receiver<bool>,
}

impl Player {
    pub fn is_playing(self) -> bool {
        if announces(self) {
            // It can't say that it was closed by force
            let playing = KNOWN.lock().unwrap().get(&self).is_some_and(|k| k.playing);
            return playing && self.is_running();
        }
        self.ask_now().0
    }

    /// True if what we know comes from its announcements, false if we ask it with osascript.
    pub fn announces(self) -> bool {
        announces(self)
    }

    /// And when we asked.
    pub fn ask_now(self) -> (bool, Instant) {
        let asked_at = Instant::now();
        (know(self, self.ask(), asked_at, false), asked_at)
    }

    pub fn watch(self) -> Watcher {
        let (tx, announcements) = channel();
        WATCHERS.lock().unwrap().push((self, tx));
        Watcher { player: self, announcements }
    }
}

impl Watcher {
    /// What it does now. What it announced before, e.g. while it was switched off, is old: it isn't news anymore.
    pub fn now(&self) -> (bool, Instant) {
        self.forget_old();
        self.player.ask_now()
    }

    fn forget_old(&self) {
        while self.announcements.try_recv().is_ok() {}
    }

    /// Waits until the app may have started or stopped: is it playing, and since when we know it.
    pub fn next(&self) -> (bool, Instant) {
        let announces = announces(self.player);
        let Ok(mut playing) = self.announcements.recv_timeout(if announces { CHECK_EVERY } else { ASK_EVERY }) else {
            let known = KNOWN.lock().unwrap().get(&self.player).map(|known| (known.playing, known.at));
            return match known {
                Some((playing, at)) if !worth_asking(playing, announces, platform::sends_sound(self.player)) => (playing, at),
                _ => self.player.ask_now(),
            };
        };
        let mut at = Instant::now();
        while !playing && let Ok(next) = self.announcements.recv_timeout(BETWEEN_SONGS) {
            playing = next;
            if next {
                at = Instant::now();
            }
        }
        (playing, at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_music_app_is_asked_only_when_its_sound_does_not_match() {
        for announces in [false, true] {
            assert!(!worth_asking(false, announces, Some(false)), "paused for days");
            assert!(worth_asking(false, announces, Some(true)), "it started and didn't say it");
            assert!(worth_asking(true, announces, Some(false)), "it stopped or was closed, and didn't say it");
            assert!(worth_asking(false, announces, None) && worth_asking(true, announces, None), "asking costs nothing");
        }
        assert!(worth_asking(true, false, Some(true)), "a pause would be seen only when its sound ends, 2 s later");
        assert!(!worth_asking(true, true, Some(true)), "it says it when it pauses");
    }

    // One test: what we know about the apps is shared by the whole program
    #[test]
    fn announcements_count_at_once_and_old_answers_do_not() {
        let player = Player::AppleMusic;
        let watcher = player.watch();
        let before = Instant::now();
        announced(player, true);
        assert!(watcher.next().0);
        assert!(know(player, false, before, false), "asked before it started: too old");

        announced(player, false);
        announced(player, true);
        assert!(watcher.next().0, "between two songs");

        announced(player, false);
        assert!(!watcher.next().0);
        assert!(!know(player, false, Instant::now(), false));

        // A command that didn't work
        announced(player, true);
        assert!(!player.answered(false, false) && know(player, false, before, false), "it still plays");
        assert!(player.answered(true, false) && !know(player, true, before, false), "it's paused");

        // Switched off in the list meanwhile
        announced(player, true);
        announced(player, false);
        watcher.forget_old();
        assert!(watcher.announcements.try_recv().is_err(), "old ones aren't news when you switch it on again");
    }
}
