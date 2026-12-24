// A pause that got no answer in time, e.g. the first command after the Mac starts, or an app that is
// still opening. We can't tell whether it arrived, so we go on in the background, for as long as the
// sound that wanted it goes on.
use crate::grace::{self, After};
use crate::state::{Held, Hub, Told};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// Nobody waits for these tries, so the app has more time. The first osascript after the Mac starts took
/// 5.6 s (measured in guide 21).
const PATIENT: Duration = Duration::from_secs(30);
const TRY_AGAIN_AFTER: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq)]
enum End {
    Paused,
    /// It said no: it goes on playing
    Refused,
    /// The sound that wanted the pause is over. `paused`: ours came too late, and stopped the app
    TooLate { paused: bool },
}

fn until_paused(mut pause: impl FnMut() -> Told, plays: impl Fn() -> bool, wanted: impl Fn() -> bool, wait: impl Fn()) -> End {
    loop {
        if !wanted() {
            return End::TooLate { paused: false };
        }
        if !plays() {
            return End::Paused; // a command we gave up on arrived after all
        }
        match pause() {
            Told::Done if wanted() => return End::Paused,
            Told::Done => return End::TooLate { paused: true },
            Told::Failed => return End::Refused,
            Told::NoAnswer => wait(),
        }
    }
}

/// `held` got no answer to our pause. Call it with `hub.music` held: what the app announces from now on is
/// ours. The tries don't hold it: an app that doesn't answer would block the other music and films.
pub fn keep_trying(held: Held, hub: &Hub) {
    static TRIES: AtomicU64 = AtomicU64::new(0);
    let id = TRIES.fetch_add(1, Ordering::SeqCst);
    hub.state.lock().unwrap().pausing.insert(held.id(), id);
    let hub = hub.clone();
    std::thread::spawn(move || {
        let wanted = || {
            let state = hub.state.lock().unwrap();
            state.enabled && state.app_on(held.id()) && state.pausing.get(held.id()) == Some(&id)
        };
        let end = until_paused(|| held.pause_within(PATIENT), || held.plays(), wanted, || std::thread::sleep(TRY_AGAIN_AFTER));
        log!("{held:?}, slow to answer: {end:?}");
        let _music = hub.music.lock().unwrap();
        let mut state = hub.state.lock().unwrap();
        match state.pausing.get(held.id()) {
            Some(last) if *last != id => return, // a newer sound wants the pause too, and tries by itself
            _ => state.pausing.remove(held.id()),
        };
        if end == End::Paused {
            return;
        }
        if let Held::Music(player) = held
            && end != (End::TooLate { paused: true })
        {
            state.commands.remove(&player); // the next pause is yours
        }
        if state.paused == Some(held) {
            state.paused = None;
        }
        if end == (End::TooLate { paused: true }) {
            // As if the pause had come in time, and the sound had ended now
            state.paused = Some(held);
            state.paused_at = SystemTime::now();
            drop(state);
            grace::schedule(After::VideoPaused, &hub);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// An app that answers the pause at the `answers`th try; the sound that wanted it ends during try `over`.
    fn tries(answers: u32, answer: Told, over: u32) -> (End, u32) {
        let tried = Cell::new(0);
        let end = until_paused(
            || {
                tried.set(tried.get() + 1);
                if tried.get() < answers { Told::NoAnswer } else { answer }
            },
            || true,
            || tried.get() < over,
            || {},
        );
        (end, tried.get())
    }

    #[test]
    fn a_slow_pause_is_tried_again_until_it_works() {
        assert_eq!(tries(3, Told::Done, u32::MAX), (End::Paused, 3));
    }

    #[test]
    fn an_app_that_says_no_is_left_alone() {
        assert_eq!(tries(2, Told::Failed, u32::MAX), (End::Refused, 2));
    }

    #[test]
    fn when_the_film_is_over_the_music_is_not_paused_anymore() {
        assert_eq!(tries(u32::MAX, Told::Done, 2), (End::TooLate { paused: false }, 2));
        assert_eq!(tries(2, Told::Done, 2), (End::TooLate { paused: true }, 2), "it must play again");
    }

    #[test]
    fn a_command_we_gave_up_on_may_still_have_arrived() {
        let end = until_paused(|| panic!("it doesn't play anymore"), || false, || true, || {});
        assert_eq!(end, End::Paused);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pause_slower_than_the_limit_works_in_the_end() {
        use crate::applescript::{ran, run_within};
        let last = Cell::new(Told::Failed);
        let slow = |limit| {
            let mut command = std::process::Command::new("sleep");
            command.arg("0.6");
            last.set(ran(run_within(command, limit)));
            last.get()
        };
        assert_eq!(slow(Duration::from_millis(200)), Told::NoAnswer);
        assert_eq!(until_paused(|| slow(PATIENT), || true, || true, || {}), End::Paused);
        assert_eq!(last.get(), Told::Done);
    }
}
