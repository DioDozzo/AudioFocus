use crate::music;
use crate::state::{too_long_ago, Command, Held, Hub, MINUTE};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// Which sound ended.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum After {
    VideoEnded,
    VideoPaused,
    VideoMuted,
    /// You stopped a music app.
    MusicStopped,
    /// A listed app can't be heard anymore.
    App { why: crate::sound_sources::Silence, next_may_start: bool },
}

impl After {
    fn from_app(self) -> bool {
        !matches!(self, After::VideoEnded | After::VideoPaused | After::VideoMuted | After::MusicStopped)
    }

    /// True if another one may start by itself right after: the next video, episode or voice message.
    fn next_may_start(self) -> bool {
        match self {
            After::App { next_may_start, .. } => next_may_start,
            _ => self == After::VideoEnded,
        }
    }
}

/// The browsers answer right away; an extension older than 0.2.2 never does.
const BROWSER_ANSWER: Duration = Duration::from_secs(1);

pub fn cancel(grace_id: &AtomicU64) {
    grace_id.fetch_add(1, Ordering::SeqCst);
}

/// A sound ended: after the wait chosen in the settings, give back the one before it.
/// Only the last sound we paused: a video if a browser has one, otherwise the music or a film. During a call
/// nothing comes back, you choose what to play over it: only what another call paused while it rang does.
pub fn schedule(after: After, hub: &Hub) {
    // Counts the timers started by an app. Separate from grace_id, which the browsers change too:
    // closing a tab right after a call must not leave the video paused.
    static APP_STOPS: AtomicU64 = AtomicU64::new(0);
    if after.from_app() {
        APP_STOPS.fetch_add(1, Ordering::SeqCst);
    }
    let my_stop = APP_STOPS.load(Ordering::SeqCst);
    let my_id = hub.grace_id.fetch_add(1, Ordering::SeqCst) + 1;
    let wait_secs = {
        let state = hub.state.lock().unwrap();
        if after.next_may_start() { state.after_video_ends.secs() } else { state.resume_after_pause.secs() }
    };
    log!("{after:?}: timer {my_id}, wait {wait_secs}s");

    let hub = hub.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(wait_secs));
        while crate::sound_sources::too_soon_to_tell() {
            std::thread::sleep(Duration::from_millis(50));
        }
        let same_id = || hub.grace_id.load(Ordering::SeqCst) == my_id;
        // Another app started, or stopped after this timer began: a later timer gives the sound back.
        let app_took_over = || {
            hub.state.lock().unwrap().playing.delay_resume()
                || (after.from_app() && APP_STOPS.load(Ordering::SeqCst) != my_stop)
        };
        if app_took_over() || (!after.from_app() && !same_id()) {
            log!("{after:?}: timer {my_id} cancelled");
            return;
        }

        let mut oldest = 0; // the first order whose videos may come back
        if hub.state.lock().unwrap().playing.in_call() {
            let ring = {
                let _music = hub.music.lock().unwrap(); // a pause still going on must be remembered first
                hub.state.lock().unwrap().keep_what_a_ring_paused()
            };
            let Some(ring) = ring else {
                log!("{after:?}: you are in a call, nothing comes back by itself");
                hub.tell_browsers(r#"{"type":"forgetVideo"}"#);
                return;
            };
            log!("{after:?}: you are in a call, only what the other one paused while it rang comes back");
            oldest = crate::events::order(ring);
        }

        // After the music, only a video you had interrupted with it can come back. A muted one goes on
        // playing by itself.
        let video_under_music = after == After::MusicStopped && take_video_under_music(&hub);
        if video_under_music || !matches!(after, After::VideoMuted | After::MusicStopped) {
            let may_resume = {
                let state = hub.state.lock().unwrap();
                state.enabled && state.resume_media
            };
            // While music plays nothing comes back. A video waiting for that music to stop goes on waiting.
            if !may_resume || music::any_playing() {
                if !may_resume || hub.state.lock().unwrap().video_under_music.is_none() {
                    hub.tell_browsers(r#"{"type":"forgetVideo"}"#);
                }
            } else if app_took_over() {
                return; // asking the music apps can take seconds
            } else if !video_in_another_browser(&hub) {
                let hold = {
                    let state = hub.state.lock().unwrap();
                    oldest_to_resume(state.last_hold, state.forget_after).max(oldest)
                };
                // Asked anyway: a browser where something still plays says it
                let answers = hub.nothing_to_resume.load(Ordering::SeqCst);
                let browsers = {
                    hub.tell_browsers(&format!(r#"{{"type":"resumeVideo","hold":{hold}}}"#))
                };
                let asked_at = Instant::now();
                while same_id()
                    && hub.nothing_to_resume.load(Ordering::SeqCst) - answers < browsers
                    && asked_at.elapsed() < BROWSER_ANSWER
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }

        // A video that plays again changes grace_id: then the music waits for its end.
        if !same_id() || app_took_over() {
            log!("{after:?}: the music stays as it is");
            return;
        }
        resume_last(&hub, after);
    });
}

/// The browsers play again only what an order with this number, or a later one, paused. The number is the time in
/// milliseconds. `last_hold`: the last order that paused a video you could hear. A muted one can be paused after
/// it, and we never hear of that: so an old `last_hold` says nothing about what waits in the browsers now.
fn oldest_to_resume(last_hold: u64, forget_after: u16) -> u64 {
    if forget_after == 0 {
        return last_hold;
    }
    let too_old = SystemTime::now() - MINUTE * u32::from(forget_after);
    last_hold.max(too_old.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64))
}

/// How long the browsers have to say a video still plays in them.
const STILL_PLAYING_WITHIN: Duration = Duration::from_millis(200);

/// Each browser looks at its own tabs before it plays a video again, but not at the other browsers.
fn video_in_another_browser(hub: &Hub) -> bool {
    if !hub.many_browsers() {
        return false;
    }
    let before = hub.grace_id.load(Ordering::SeqCst);
    hub.tell_browsers(r#"{"type":"reportPlaying"}"#);
    std::thread::sleep(STILL_PLAYING_WITHIN);
    hub.grace_id.load(Ordering::SeqCst) != before // a video that plays changes it
}

/// True if a video waits for the music you just stopped. Not anymore after this.
fn take_video_under_music(hub: &Hub) -> bool {
    if music::any_playing() {
        return false; // you stopped one music app and another plays
    }
    let (since, forget) = {
        let mut state = hub.state.lock().unwrap();
        (state.video_under_music.take(), state.forget_after)
    };
    let Some(since) = since else { return false };
    if too_long_ago(since, forget) {
        log!("the video was paused too long ago, forget it");
        hub.tell_browsers(r#"{"type":"forgetVideo"}"#);
        return false;
    }
    true
}

/// The music or the film we paused last.
fn resume_last(hub: &Hub, after: After) {
    let _music = hub.music.lock().unwrap();
    {
        let mut state = hub.state.lock().unwrap();
        // The sound is over before these answered our pause: they still play
        let still_play = std::mem::take(&mut state.pausing);
        if state.paused.is_some_and(|held| still_play.contains_key(held.id())) {
            log!("{after:?}: {:?} never paused, so there is nothing to resume", state.paused);
            state.paused = None;
        }
        if !state.enabled || state.paused.is_none() {
            return;
        }
        if !state.resume_media {
            // Forget the pause, so turning the switch back on never resumes something later by surprise.
            log!("{after:?}: resume media is off, forget the pause");
            state.paused = None;
            return;
        }
        if too_long_ago(state.paused_at, state.forget_after) {
            log!("{after:?}: paused too long ago, forget the pause");
            state.paused = None;
            return;
        }
    }
    if music::any_playing() {
        log!("{after:?}: other music is already playing");
        return;
    }
    // Taken only now: you may have switched something off while the music apps answered. And taken in a line of
    // its own: inside the `match` the state would stay locked, with the window, while the film answers.
    let held = hub.state.lock().unwrap().paused.take();
    let player = match held {
        Some(Held::Music(player)) => player,
        Some(Held::Film(film)) => {
            if film.is_running() {
                log!("{after:?}: play the film in {} again", film.id);
                hub.state.lock().unwrap().films_paused.remove(film.id);
                film.play();
            }
            return;
        }
        None => return,
    };
    if !player.is_running() {
        return;
    }
    let fade_in = {
        let mut state = hub.state.lock().unwrap();
        state.commands.insert(player, Command::Resumed(Instant::now()));
        state.playing.another_sound();
        state.fade_in
    };
    log!("{after:?}: resume {player:?}");
    player.resume(fade_in);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Milliseconds since 1970, like the numbers of the orders.
    fn minutes_ago(minutes: u64) -> u64 {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap();
        (now - Duration::from_secs(minutes * 60)).as_millis() as u64
    }

    #[test]
    fn a_video_paused_too_long_ago_is_forgotten_like_the_music() {
        let comes_back = |hold: u64, last: u64, forget_after| hold >= oldest_to_resume(last, forget_after);
        let (old, recent) = (minutes_ago(20), minutes_ago(10));
        assert!(!comes_back(old, old, 15));
        assert!(comes_back(recent, recent, 15));
        assert!(comes_back(old, old, 0), "Never");
        assert!(!comes_back(old, recent, 0), "only the last one comes back");
    }

    /// The app never hears of a muted video that is paused: `last` is of an older one that you could hear.
    #[test]
    fn a_muted_video_paused_now_comes_back_also_long_after_another_one() {
        let comes_back = |hold: u64, last: u64| hold >= oldest_to_resume(last, 30);
        assert!(comes_back(minutes_ago(0), minutes_ago(60)));
        assert!(comes_back(minutes_ago(0), 0));
        assert!(!comes_back(minutes_ago(60), 0), "muted, but paused too long ago");
    }
}
