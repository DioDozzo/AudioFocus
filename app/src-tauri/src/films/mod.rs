// Films in other apps: AudioFocus pauses them for other sounds and plays them again after, like the
// music. Only the apps listed here: the others go on playing, and their volume isn't lowered either.
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;

use crate::state::Told;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(target_os = "macos")]
use std::{collections::HashMap, sync::{LazyLock, Mutex}, time::Instant};
use std::time::Duration;

#[derive(Debug, PartialEq, Eq)]
pub struct Film {
    /// Bundle ID, or the name of its program on Windows
    pub id: &'static str,
    /// For the notification when macOS's own pause stops working
    pub name: &'static str,
    pub how: How,
}

#[derive(Debug, PartialEq, Eq)]
pub enum How {
    /// Its own AppleScript commands: they reach it behind other windows, hidden or in full screen, and
    /// never bring it to the front (measured in guide 22)
    /// `playing`: asks whether the film plays, if the app can say
    AppleScript { pause: &'static str, play: &'static str, playing: Option<&'static str> },
    /// macOS's own pause and play, for an app without AppleScript. They go to the last app that started
    /// playing as a player, whatever app we name: we send them only while that's this one, and only for
    /// a voice message or a call, which don't become players (measured in guide 23). Music and videos in
    /// a browser do, so for them the film goes on as before.
    System,
    /// Its own player for Windows: see media_windows.rs
    #[cfg(windows)]
    Player,
}

/// To add an app: one line. The film apps that aren't built in pause only once you add them.
#[cfg(target_os = "macos")]
pub const FILMS: &[Film] = &[
    Film { id: "com.apple.QuickTimePlayerX", name: "QuickTime", how: How::AppleScript { pause: "pause document 1", play: "play document 1", playing: Some("playing of document 1") } },
    // Its "player state" says "stopped" while a video plays: never ask it
    Film { id: "com.apple.TV", name: "TV", how: How::AppleScript { pause: "pause", play: "play", playing: None } },
    // Hidden or on another desktop it pauses by itself (seen in guide 23)
    Film { id: "com.amazon.aiv.AIVApp", name: "Prime Video", how: How::System },
];
/// Measured in guide 06. Movies & TV minimized and paused for a while (30 s is fine, 60 s isn't): Windows suspends
/// it, and it plays again without sound until you open its window. Nothing else wakes it up.
#[cfg(not(target_os = "macos"))]
pub const FILMS: &[Film] = &[
    Film { id: "microsoft.media.player.exe", name: "Media Player", how: How::Player },
    Film { id: "video.ui.exe", name: "Movies & TV", how: How::Player },
    // VLC and MPC-HC aren't here: as they come, Windows has no player for them (guide 42)
    Film { id: "potplayermini64.exe", name: "PotPlayer", how: How::Player },
];

pub fn find(id: &str) -> Option<&'static Film> {
    FILMS.iter().find(|film| film.id == id)
}

/// What the film app says about its film, for the ears, which look ten times a second and never wait: it's
/// asked in the background, and the answer comes with one of the next looks. None if it can't say.
#[cfg(target_os = "macos")]
pub fn says(id: &str) -> Option<bool> {
    let film = find(id).filter(|film| film.can_say())?;
    static ANSWERS: LazyLock<Mutex<HashMap<&'static str, Answer>>> = LazyLock::new(Default::default);
    let mut answers = ANSWERS.lock().unwrap();
    let answer = answers.entry(film.id).or_default();
    if !answer.asking && answer.at.is_none_or(|at| at.elapsed() >= ASK_EVERY) {
        answer.asking = true;
        std::thread::spawn(|| {
            let plays = film.is_playing();
            ANSWERS.lock().unwrap().insert(film.id, Answer { plays, at: Some(Instant::now()), asking: false });
        });
    }
    answer.plays.filter(|_| answer.at.is_some_and(|at| at.elapsed() < ASK_EVERY * 2))
}

const ASK_EVERY: Duration = Duration::from_secs(2);

#[cfg(target_os = "macos")]
#[derive(Default)]
struct Answer {
    plays: Option<bool>,
    at: Option<Instant>,
    asking: bool,
}

/// macOS's own pause didn't pause a film once: Apple may have closed that way. Not tried again until
/// AudioFocus starts again.
static SYSTEM_PAUSE_BROKEN: AtomicBool = AtomicBool::new(false);

/// Counts our "play" commands: a film we played again meanwhile isn't checked.
static PLAYED: AtomicU64 = AtomicU64::new(0);

/// A paused film lets the screen go after 2 s and goes on "sending sound" for 5–7 (guides 22 and 29): one that
/// still does both after this long wasn't paused.
const CHECK_AFTER: Duration = Duration::from_secs(9);

impl Film {
    fn can_say(&self) -> bool {
        matches!(self.how, How::AppleScript { playing: Some(_), .. })
    }

    /// Only for a voice message or a call, not for music or a video in a browser.
    pub fn only_for_apps(&self) -> bool {
        self.how == How::System
    }

    /// `Failed` if it goes on: you told macOS not to let AudioFocus control it, or another app would have
    /// got the command.
    pub fn pause_within(&'static self, limit: Duration) -> Told {
        if self.how == How::System && SYSTEM_PAUSE_BROKEN.load(Ordering::SeqCst) {
            log!("{}: macOS's own pause didn't work before, so the film goes on", self.id);
            return Told::Failed;
        }
        let told = platform::pause(self, limit);
        #[cfg(target_os = "macos")]
        if told == Told::Done && self.how == How::System {
            self.check_later();
        }
        told
    }

    pub fn play(&'static self) {
        if self.how == How::System && SYSTEM_PAUSE_BROKEN.load(Ordering::SeqCst) {
            return;
        }
        PLAYED.fetch_add(1, Ordering::SeqCst);
        platform::play(self);
    }

    /// After its pause a film still sends sound for a while (QuickTime 5–7 s): only the app knows whether
    /// it plays. None if it can't say.
    pub fn is_playing(&'static self) -> Option<bool> {
        platform::is_playing(self)
    }

    /// The same, also for an app that can't say: then its sound or the screen tell. Up to 2 s after a pause it
    /// may still say yes.
    pub fn plays_now(&'static self) -> bool {
        self.is_running() && self.is_playing().unwrap_or_else(|| {
            #[cfg(target_os = "macos")]
            return platform::seems_to_play(self);
            #[cfg(not(target_os = "macos"))]
            true
        })
    }

    /// False if the app was closed: playing would open it again.
    pub fn is_running(&'static self) -> bool {
        platform::is_running(self)
    }

    /// If Apple closes the way, the log says so ("Feedback" sends it). A
    /// notification tells you too, once for each version of macOS.
    #[cfg(target_os = "macos")]
    fn check_later(&'static self) {
        let played = PLAYED.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            // Looked at all along, not only at the end: you may play it again soon after its pause
            if paused_within(CHECK_AFTER, || platform::seems_to_play(self)) {
                log!("{}: system pause worked", self.id);
            } else if PLAYED.load(Ordering::SeqCst) == played {
                // If we played it again meanwhile, its sound says nothing about the pause
                log!(
                    "{}: system pause didn't work, it still plays {CHECK_AFTER:?} later: AudioFocus won't use it again until it restarts",
                    self.id
                );
                SYSTEM_PAUSE_BROKEN.store(true, Ordering::SeqCst);
                platform::tell_once(self);
            }
        });
    }
}

/// True as soon as it doesn't play once.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn paused_within(limit: Duration, plays: impl Fn() -> bool) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < limit {
        if !plays() {
            return true;
        }
        std::thread::sleep(limit / 40);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_film_you_play_again_soon_after_its_pause_was_paused() {
        let looks = Cell::new(0);
        let quiet_for_a_moment = || {
            looks.set(looks.get() + 1);
            looks.get() != 5
        };
        assert!(paused_within(Duration::from_millis(400), quiet_for_a_moment));
        assert!(!paused_within(Duration::from_millis(400), || true), "it never paused");
    }
}
