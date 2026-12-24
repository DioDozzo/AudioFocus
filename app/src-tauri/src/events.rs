use crate::grace::{self, After};
use crate::music::{PLAYERS, Player};
use crate::films::FILMS;
use crate::state::{ANSWER_WITHIN, Activity, AppState, Command, Held, Hub, Source, Told};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime};

/// How long the browsers have to say they paused a video because you started the music.
const VIDEO_PAUSED_WITHIN: Duration = Duration::from_millis(2500);

/// A film we just paused may still seem to play for this long.
const PAUSE_SEEN_WITHIN: Duration = Duration::from_secs(3);

/// `hold`: the number of an order to pause, from a video that starts or one that was paused.
pub fn handle(event: &str, hold: Option<u64>, hub: &Hub) {
    match event {
        "browser.mediaEnded" => grace::schedule(After::VideoEnded, hub),
        "browser.becameAudible" | "browser.mediaUnmuted" => {
            // Only a video has a number: a web game doesn't pause the videos, as inside one browser. The browser it
            // comes from knows its own number, and has already paused its other tabs if you want so.
            if let Some(hold) = hold
                && hub.many_browsers()
                && hub.state.lock().unwrap().enabled
            {
                pause_videos(hub, hold);
            }
            let already = {
                let mut state = hub.state.lock().unwrap();
                state.playing.another_sound();
                state.ring = None;
                state.video_under_music = None; // a video plays now: this is the sound
                state.playing.now()
            };
            sound_started(event, &already, false, hub);
        }
        "browser.mediaMuted" => {
            let should_resume = {
                let _music = hub.music.lock().unwrap(); // a pause still going on must be remembered first
                let state = hub.state.lock().unwrap();
                state.enabled && state.resume_on_mute && state.paused.is_some()
            };
            if should_resume {
                grace::schedule(After::VideoMuted, hub);
            } else {
                log!("muted → no resume");
                grace::cancel(&hub.grace_id);
            }
        }
        "browser.mediaPausedByUser" => grace::schedule(After::VideoPaused, hub),
        // The last sound we paused is now a video: only that one comes back
        "browser.videoHeld" => {
            let already = hub.state.lock().unwrap().playing.before_video_held();
            let _music = hub.music.lock().unwrap();
            let mut state = hub.state.lock().unwrap();
            state.playing.paused_next_to(already);
            state.last_hold = state.last_hold.max(hold.unwrap_or(0));
            if state.music_started.is_some_and(|at| at.elapsed() < VIDEO_PAUSED_WITHIN) {
                log!("a video was paused because you started the music → it comes back after the music");
                state.video_under_music = Some(SystemTime::now());
            }
            if let Some(held) = state.paused.take() {
                log!("a video was paused after {held:?} → forget {held:?}");
            }
        }
        // Answer to "resumeVideo": see grace::schedule
        "browser.nothingToResume" => {
            hub.nothing_to_resume.fetch_add(1, Ordering::SeqCst);
        }
        other => log!("ignore event: {other:?}"),
    }
}

/// Something started: every browser pauses its videos, and may play them again later. `hold` tells which order is
/// the last one, also between browsers: it's the time in milliseconds, as the extension counts it.
fn pause_videos(hub: &Hub, hold: u64) {
    hub.tell_browsers(&format!(r#"{{"type":"pauseVideo","forApp":true,"hold":{hold}}}"#));
}

/// The number of an order given at that time.
pub fn order(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

/// A listed app started a sound or a call: it pauses the videos too. Only now, so you can still play
/// a video during a call, and pauses it again when you answer another one. `rings`: a call you haven't answered yet.
pub fn app_started(source: &Source, rings: bool, hub: &Hub) {
    let app = &source.0;
    let pid = crate::sound_sources::app_pid(app);
    let film = (source.1 == Activity::Sound).then(|| crate::films::find(app)).flatten();
    let film = film.filter(|_| hub.state.lock().unwrap().app_on(app));
    // An app that can't say it: we only wonder after our own pause. Otherwise its film may have had a silent scene.
    let we_paused_it = film.is_some_and(|film| hub.state.lock().unwrap().films_paused.contains_key(film.id));
    let film_plays = film.and_then(|film| film.is_playing().or_else(|| we_paused_it.then(|| film.plays_now())));
    let (enabled, already) = {
        let mut state = hub.state.lock().unwrap();
        match film_plays {
            Some(false) => {
                log!("{app}: sound after its pause, the film doesn't play");
                state.playing.not_playing(source, pid);
                return;
            }
            Some(true) => {
                state.playing.plays_again(source);
                state.films_paused.remove(app.as_str());
            }
            None => {}
        }
        // A film we paused plays again: you started it, so there is nothing left to resume
        if film.is_some() && state.paused.is_some_and(|held| matches!(held, Held::Film(_)) && held.id() == app) {
            log!("you played {app} again → nothing to resume");
            state.paused = None;
        }
        let already = state.playing.started(source, pid);
        if already.is_some() {
            // One that rings again before the music is back goes on with what the first one paused
            state.ring = rings.then(|| state.ring.unwrap_or_else(SystemTime::now));
        }
        (state.enabled, already)
    };
    let Some(already) = already else {
        log!("{app}: it was only a silent moment");
        return;
    };
    if enabled {
        pause_videos(hub, order(SystemTime::now()));
    }
    sound_started(app, &already, true, hub);
}

pub fn app_stopped(source: &Source, why: crate::sound_sources::Silence, hub: &Hub) {
    use crate::apps::Role;
    use crate::sound_sources::Silence;
    let next_may_start = {
        let Some(short) = stopped(source, &hub.music, &hub.state) else { return };
        let state = hub.state.lock().unwrap();
        // A game or a podcast can go quiet for a moment at any time
        let any_sound = state.apps.iter().any(|a| a.id == source.0 && a.role == Role::Sound);
        any_sound || (why == Silence::Ended && !short)
    };
    grace::schedule(After::App { why, next_may_start }, hub);
}

/// See `PlayingApps::stopped`. On Windows a film says it's paused before we have remembered that we paused it: a pause
/// still going on comes first, or the film would play again over the sound that paused it.
fn stopped(source: &Source, music: &Mutex<()>, state: &Mutex<AppState>) -> Option<bool> {
    let _music = music.lock().unwrap();
    state.lock().unwrap().playing.stopped(source)
}

/// `already`: what the listed apps were playing before this sound. `from_app`: a listed app, not a
/// browser.
fn sound_started(what: &str, already: &BTreeSet<Source>, from_app: bool, hub: &Hub) {
    grace::cancel(&hub.grace_id);
    let _music = hub.music.lock().unwrap();
    if !hub.state.lock().unwrap().enabled {
        log!("disabled → ignore {what}");
    } else {
        pause_players(hub, None, already, from_app);
    }
}

/// The music apps and the films that play. `from_app`: for a voice message or a call (a listed app),
/// which pauses also the films that only macOS's own pause reaches. Call it with `hub.music` held and
/// `hub.state` free.
fn pause_players(hub: &Hub, except: Option<Player>, already: &BTreeSet<Source>, from_app: bool) {
    let on = |id: &str| {
        let state = hub.state.lock().unwrap();
        state.enabled && state.app_on(id)
    };
    // The films first: when music played next to one, it's the music that comes back. Such a film
    // usually only seems to play: an app goes on "sending sound" for a while after a pause.
    for film in FILMS {
        // Only one that was playing before: the film that starts now doesn't pause itself
        if !already.contains(&(film.id.to_string(), Activity::Sound)) || !on(film.id) {
            continue;
        }
        if film.only_for_apps() && !from_app {
            log!("the film in {} goes on: only a voice message or a call pauses it", film.id);
            continue;
        }
        // You paused it yourself, or we did for an older sound: it must not start again after this one
        let just_paused = hub.state.lock().unwrap().films_paused.get(film.id).is_some_and(|at| at.elapsed() < PAUSE_SEEN_WITHIN);
        if just_paused || !film.plays_now() {
            log!("the film in {} doesn't play → nothing to pause", film.id);
            continue;
        }
        log!("→ pausing the film in {}", film.id);
        pause(Held::Film(film), already, hub);
    }
    for &player in PLAYERS {
        // Asked again after the answer: you may have switched it off meanwhile
        if Some(player) == except || !on(player.bundle_id()) {
            continue;
        }
        let asked_at = Instant::now();
        if !player.is_playing() {
            let how = if player.announces() { "from what it announced" } else { "asked" };
            log!("{player:?} doesn't play ({how}, {:.1?}) → nothing to pause", asked_at.elapsed());
            continue;
        }
        if !on(player.bundle_id()) {
            continue;
        }
        log!("→ pausing {player:?}");
        pause(Held::Music(player), already, hub);
    }
}

fn pause(held: Held, already: &BTreeSet<Source>, hub: &Hub) {
    let told = held.pause_within(ANSWER_WITHIN);
    if remember(held, told, already, &hub.state) {
        hub.tell_browsers(r#"{"type":"forgetVideo"}"#);
    }
    if told == Told::NoAnswer {
        crate::pausing::keep_trying(held, hub);
    }
}

/// This is the last sound we paused now, and the only one that may come back. If the pause failed it goes on: there
/// is nothing to resume, and the next pause is yours. True if a video that waited for the music is forgotten.
fn remember(held: Held, told: Told, already: &BTreeSet<Source>, state: &Mutex<AppState>) -> bool {
    if told == Told::Failed {
        log!("{held:?} goes on: nothing to resume");
        return false;
    }
    let mut state = state.lock().unwrap();
    match held {
        Held::Music(player) => {
            state.commands.insert(player, Command::Paused(Instant::now()));
        }
        Held::Film(film) => {
            state.films_paused.insert(film.id, Instant::now());
        }
    }
    state.paused = Some(held);
    state.paused_at = SystemTime::now();
    state.playing.paused_next_to(already.clone());
    state.video_under_music.take().is_some()
}

pub fn music_changed(player: Player, started: bool, asked_at: Instant, hub: &Hub) {
    let _music = hub.music.lock().unwrap();
    let mut state = hub.state.lock().unwrap();
    if !state.app_on(player.bundle_id()) {
        return;
    }
    if state.was_us(player, started, asked_at) {
        return;
    }
    if started {
        state.playing.another_sound();
        state.ring = None;
        state.pausing.remove(player.bundle_id());
        if state.paused == Some(Held::Music(player)) {
            state.paused = None; // it plays because you want it: nothing left to resume
        }
    }
    if !state.enabled {
        return;
    }
    if started {
        log!("you started {player:?} → the last sound wins");
        // Like a video in a browser: a film we paused before is older than this music, and stays paused
        if let Some(held @ Held::Film(_)) = state.paused {
            log!("forget {held:?}: it was paused before the music");
            state.paused = None;
        }
        let remember = state.resume_previous_music;
        let already = state.playing.now();
        // With "Resume media" a video that plays now is paused like for a call, to play again later
        let started = state.resume_media.then(Instant::now);
        let waiting = state.video_under_music.is_some();
        state.music_started = started;
        if started.is_none() {
            state.video_under_music = None;
        }
        drop(state);
        grace::cancel(&hub.grace_id);
        match started {
            Some(at) => {
                pause_videos(hub, order(SystemTime::now()));
                if !waiting {
                    forget_older_videos(hub, at);
                }
            }
            None => {
                hub.tell_browsers(r#"{"type":"pauseVideo"}"#);
            }
        }
        pause_players(hub, Some(player), &already, false);
        let mut state = hub.state.lock().unwrap();
        if !remember && matches!(state.paused, Some(Held::Music(_))) {
            state.paused = None;
        }
    } else if state.video_under_music.is_some()
        || matches!(state.paused, Some(Held::Film(_)))
        || (state.resume_previous_music && state.paused.is_some())
    {
        log!("you stopped {player:?}");
        drop(state);
        grace::schedule(After::MusicStopped, hub);
    }
}

/// No video was playing when you started the music: whatever the browsers still remember from before
/// is older than the music, and must not come back after it.
fn forget_older_videos(hub: &Hub, music_started: Instant) {
    let hub = hub.clone();
    std::thread::spawn(move || {
        std::thread::sleep(VIDEO_PAUSED_WITHIN);
        let nothing = {
            let state = hub.state.lock().unwrap();
            state.video_under_music.is_none() && state.music_started == Some(music_started)
        };
        if nothing {
            hub.tell_browsers(r#"{"type":"forgetVideo"}"#);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_that_says_it_is_paused_before_we_remember_it_starts_no_timer() {
        let film: Source = ("film".into(), Activity::Sound);
        let (music, state) = (Mutex::new(()), Mutex::new(crate::state::tests::state_after(None)));
        state.lock().unwrap().playing.started(&film, None);
        std::thread::scope(|threads| {
            let pausing = music.lock().unwrap();
            let told = threads.spawn(|| stopped(&film, &music, &state));
            std::thread::sleep(Duration::from_millis(50));
            state.lock().unwrap().playing.paused_next_to([film.clone()].into());
            drop(pausing);
            assert_eq!(told.join().unwrap(), None);
        });
    }

    #[test]
    fn after_a_pause_that_did_not_work_the_next_one_is_yours() {
        let player = Player::Spotify;
        let after = |told| {
            let state = Mutex::new(crate::state::tests::state_after(None));
            remember(Held::Music(player), told, &BTreeSet::new(), &state);
            let mut state = state.into_inner().unwrap();
            let was_us = state.was_us(player, false, Instant::now());
            (state.paused.is_some(), was_us)
        };
        assert_eq!(after(Told::Done), (true, true));
        assert_eq!(after(Told::Failed), (false, false), "nothing comes back later, and your pause counts");
    }
}
