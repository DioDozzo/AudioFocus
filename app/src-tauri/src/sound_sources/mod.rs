// Ears: notice which programs start or stop making sound, and tell the app through a channel.
// They never decide anything and never wait for osascript.
#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

#[cfg(target_os = "macos")]
pub use platform::{keeps_screen_on, programs_connected, sends_sound};
pub use platform::{app_pid, configure, programs_using_audio, too_soon_to_tell};

use crate::apps::same_app;
use crate::state::{Activity, Source};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// Each listed app on its own, whatever the others are doing; its calls and its videos too.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Started(Source),
    /// A call rings: when you answer it, `Started` follows. Only on macOS
    #[cfg_attr(windows, allow(dead_code))]
    Rings(Source),
    Stopped(Source, Silence),
}

/// Why it is silent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Silence {
    /// An episode or a voice message ended, or you paused it: we can't tell them apart
    Ended,
    Muted,
    CallEnded,
}

pub fn start(tx: Sender<Heard>) {
    platform::start(tx);
}

// --- The rules, the same on macOS and Windows ---

/// A call starts when the app uses the microphone. It lasts while the same program still sends
/// sound, so switching the microphone off during the call doesn't end it.
fn in_call(was_in_call: bool, microphone: bool, sound: bool) -> bool {
    microphone || (was_in_call && sound)
}

/// Seconds of exact zeros that count as muted.
const MUTED_AFTER: f64 = 2.0;

/// WhatsApp and Discord go on "sending sound" for 2 and 10 s after the end, with zeros, but they let
/// the screen go at once (measured 13 Dec): when both happen together, this much silence is enough.
const OVER_AFTER: f64 = 0.5;
const TOGETHER: Duration = Duration::from_secs(2);

/// Without the audio permission we don't know whether an app sends zeros. A paused film lets the screen go
/// after 2 s and goes on sending sound for 5 more (QuickTime and TV, measured on 23 Dec), some apps for as
/// long as the pause lasts. A film you hid may let the screen go too and still play: then the app is asked,
/// and this time is only for those that can't say.
const OVER_WITHOUT_SCREEN: Duration = Duration::from_secs(10);

/// A program that sends sound, and has shown a video.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Video {
    /// When it last kept the screen on
    screen: Instant,
    /// Paused or ended, but its sound goes on
    over: bool,
}

/// A video sends sound and keeps the screen on; a short sound doesn't (measured 13 Dec with videos in a
/// Discord chat). A video you can't see anymore may let the screen go, so after the start its sound is
/// enough. `silence`: for how long it has sent only zeros, None if we can't know. `plays`: what the app
/// itself says, None if it can't. Call it while the program sends sound.
fn video(before: Option<Video>, now: Instant, screen: bool, silence: Option<f64>, plays: impl FnOnce() -> Option<bool>) -> Option<Video> {
    if screen {
        return Some(Video { screen: now, over: false });
    }
    let before = before?;
    let off = now.duration_since(before.screen);
    let enough = if off < TOGETHER { OVER_AFTER } else { MUTED_AFTER };
    let goes_on = if before.over {
        // Nobody listens to it anymore: that would leave macOS's purple dot on for the whole pause
        plays() == Some(true)
    } else if silence.is_some_and(|zeros| zeros < enough) {
        true
    } else {
        plays().unwrap_or(silence.is_none() && off < OVER_WITHOUT_SCREEN)
    };
    Some(Video { over: !goes_on, ..before })
}

/// macOS plays the ringtones of the apps itself, like the sounds of the notifications, and doesn't say for whom.
/// But a call that rings lights the screen, or opens a window that stays in front of the others, while it
/// sounds: 0.03 and 0.12 s after the start (WhatsApp, measured on 24 Dec). A message does neither.
#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
struct Ringing {
    /// The sound of macOS that plays now
    sound: Option<SystemSound>,
    apps: BTreeSet<String>,
    /// The windows in front that each app had before the sound, and when we looked
    in_front: HashMap<String, BTreeSet<u32>>,
    looked: Option<Instant>,
}

#[cfg(any(target_os = "macos", test))]
struct SystemSound {
    since: Instant,
    last: Instant,
}

/// What a call app shows.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Default)]
struct Shown {
    /// Since when it keeps the screen on. WhatsApp may forget to let it go after a call you decline
    screen: Option<Instant>,
    /// Its windows that stay in front of the others
    in_front: BTreeSet<u32>,
}

#[cfg(any(target_os = "macos", test))]
impl Ringing {
    /// Answered, the microphone starts up to 0.9 s after the ringtone stops: meanwhile the music must not come back.
    const OVER_AFTER: Duration = Duration::from_secs(2);
    /// The screen may light just before the sound. And how often we look at the windows while there is none: we
    /// may hear it only after the window opened.
    const TOGETHER: Duration = Duration::from_secs(1);

    /// The apps whose call rings. `system_sound`: macOS plays a sound now. `apps`: the ones that can call.
    fn look(&mut self, now: Instant, system_sound: bool, apps: &[String], shown: impl Fn(&str) -> Shown) -> BTreeSet<String> {
        self.apps.retain(|app| apps.contains(app));
        if !system_sound {
            if self.sound.as_ref().is_some_and(|sound| now - sound.last >= Self::OVER_AFTER) {
                *self = Self::default();
            }
            if self.sound.is_none() && self.looked.is_none_or(|at| now - at >= Self::TOGETHER) {
                self.in_front = apps.iter().map(|app| (app.clone(), shown(app).in_front)).collect();
                self.looked = Some(now);
            }
            return self.apps.clone();
        }
        let sound = self.sound.get_or_insert_with(|| SystemSound { since: now, last: now });
        sound.last = now;
        for app in apps {
            if self.apps.contains(app) {
                continue;
            }
            let Shown { screen, in_front } = shown(app);
            let lights = screen.is_some_and(|since| since + Self::TOGETHER >= sound.since);
            let opens = !in_front.is_subset(self.in_front.entry(app.clone()).or_insert_with(|| in_front.clone()));
            if lights || opens {
                log!("{app} rings: it {}", if lights { "lit the screen" } else { "opened a window in front" });
                self.apps.insert(app.clone());
            }
        }
        self.apps.clone()
    }
}

/// The listed apps that can call you. A film that starts during a notification lights the screen too.
#[cfg(any(target_os = "macos", test))]
fn can_ring(sources: &[(String, bool)]) -> Vec<String> {
    let calls = sources.iter().filter(|(app, videos_and_calls)| *videos_and_calls && crate::films::find(app).is_none());
    calls.map(|(app, _)| app.clone()).collect()
}

/// The sound of a program without a stop. Windows doesn't tell which app shows a video, so there a sound this
/// long is one, or a voice message: a notification is shorter.
#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
struct Stretch {
    since: Instant,
    last: Instant,
    /// It has been a video, or a voice message
    was_video: bool,
}

#[cfg(any(windows, test))]
impl Stretch {
    const VIDEO_AFTER: Duration = Duration::from_secs(3);

    fn new(now: Instant) -> Self {
        Self { since: now, last: now, was_video: false }
    }

    /// There is sound now. Many short sounds in a row are still notifications.
    fn hears(&mut self, now: Instant) {
        if !self.is_video(now) && now - self.last > Duration::from_secs_f64(OVER_AFTER) {
            self.since = now;
        }
        self.last = now;
        self.was_video |= self.is_video(now);
    }

    /// Once it is a video, a short silent moment in it isn't the end.
    fn is_video(&self, now: Instant) -> bool {
        self.last - self.since >= Self::VIDEO_AFTER && !self.is_over(now)
    }

    fn is_over(&self, now: Instant) -> bool {
        (now - self.last).as_secs_f64() >= MUTED_AFTER
    }

    /// It plays, but it's still too short to tell a video from a notification. A bit longer than that: who
    /// waits for the answer must hear first that the video started.
    fn is_too_short_to_tell(&self, now: Instant) -> bool {
        let moment = Duration::from_secs_f64(OVER_AFTER);
        now - self.last <= moment && self.last - self.since < Self::VIDEO_AFTER + moment
    }

    /// True for a video, None if it's too soon to tell. An app you add keeps the answer, so it can't depend on
    /// how soon you add it, or on a silent moment.
    fn plays_videos(&self, now: Instant) -> Option<bool> {
        (self.was_video || !self.is_too_short_to_tell(now)).then_some(self.was_video)
    }
}

/// A game on Windows can be many programs, e.g. the launcher and the match: it's open as long as one of them
/// is, and going from one to the other isn't opening it again.
#[cfg(any(windows, test))]
struct OpenGame {
    /// The number that stands for all of them
    pid: u32,
    programs: BTreeSet<u32>,
}

#[cfg(any(windows, test))]
impl OpenGame {
    /// None if none of its programs is open.
    fn look(before: Option<Self>, programs: BTreeSet<u32>) -> Option<Self> {
        let first = *programs.first()?;
        let pid = before.filter(|game| !game.programs.is_disjoint(&programs)).map_or(first, |game| game.pid);
        Some(Self { pid, programs })
    }
}

/// What the programs of the "only videos and calls" apps were doing the last time we looked.
#[derive(Default)]
struct Known {
    calls: HashSet<u32>,
    videos: HashMap<u32, Video>,
}

/// Why a listed app that sends sound doesn't count now: what kind of reason, and the details for the log.
type Unheard = HashMap<String, (&'static str, String)>;

/// A program that sends sound or uses the microphone now.
struct Program {
    /// Always the same one while it's open
    key: u32,
    /// Bundle ID, or the name of the program on Windows
    id: String,
    sound: bool,
    microphone: bool,
}

/// What only the platform knows, asked when a rule needs it.
struct Ask<'a> {
    /// How long an app has been sending only zeros, in seconds. None if we can't know
    silence: &'a dyn Fn(&str) -> Option<f64>,
    /// What the app itself says about its film. None if it can't
    plays: &'a dyn Fn(&str) -> Option<bool>,
    /// A program is showing a video now, and whether it's in a call: on macOS it keeps the screen on, on
    /// Windows see `Stretch`
    shows: &'a dyn Fn(u32, bool) -> bool,
    /// Why it isn't, for the log
    why_not: &'a dyn Fn(u32) -> String,
}

/// What you can hear now from the listed apps. `sounding` gets the ones whose sound counts, muted or
/// not: all of it for an "any sound" app, only a video for the others. `unheard`: the apps that send
/// sound that doesn't count, and why.
fn heard_now(
    programs: &[Program],
    sources: &[(String, bool)],
    known: &mut Known,
    sounding: &mut HashSet<String>,
    unheard: &mut Unheard,
    ask: &Ask,
) -> BTreeSet<Source> {
    let mut active = BTreeSet::new();
    sounding.clear();
    unheard.clear();
    let mut now = Known::default();
    for &Program { key, ref id, sound, microphone } in programs {
        let Some((app, videos_and_calls)) = sources.iter().find(|(app, _)| same_app(app, id)) else {
            continue;
        };
        if !videos_and_calls {
            if sound {
                sounding.insert(app.clone());
            }
            continue;
        }
        if in_call(known.calls.contains(&key), microphone, sound) {
            now.calls.insert(key);
            active.insert((app.clone(), Activity::Call));
        }
        if !sound {
            continue;
        }
        let shows = (ask.shows)(key, now.calls.contains(&key));
        let silence = (ask.silence)(app);
        let video = video(known.videos.get(&key).copied(), Instant::now(), shows, silence, || (ask.plays)(app));
        now.videos.extend(video.map(|video| (key, video)));
        if video.is_some_and(|video| !video.over) {
            sounding.insert(app.clone());
        } else if !now.calls.contains(&key) {
            let why = match video {
                None => ("no screen", (ask.why_not)(key)),
                Some(video) => {
                    let zeros = silence.map_or("an unknown time".into(), |zeros| format!("{zeros:.1}s"));
                    ("quiet video", format!("screen off for {:.1?}, zeros for {zeros}", video.screen.elapsed()))
                }
            };
            unheard.entry(app.clone()).or_insert(why);
        }
    }
    *known = now;
    for app in sounding.iter() {
        // macOS says "sending sound" also for a muted player: it sends zeros (measured 12 Dec, Prime
        // Video). Not in a call: there nobody talking for a moment isn't the end of the video.
        let zeros = (ask.silence)(app).unwrap_or(0.0);
        if active.contains(&(app.clone(), Activity::Call)) || zeros < MUTED_AFTER {
            active.insert((app.clone(), Activity::Sound));
        } else {
            unheard.insert(app.clone(), ("zeros", format!("it sends only zeros for {zeros:.1}s")));
        }
    }
    unheard.retain(|app, _| !active.contains(&(app.clone(), Activity::Sound)));
    active
}

/// When each film app that plays last sent its sound to Windows.
#[cfg(any(windows, test))]
type Sent = HashMap<String, Instant>;

/// A video without an audio track plays too, but sends nothing: it isn't a sound. A moment without is only new
/// headphones.
#[cfg(any(windows, test))]
fn film_sounds(app: &str, plays: bool, sends: bool, sent: &mut Sent, now: Instant) -> bool {
    if !plays {
        sent.remove(app);
    } else if sends {
        sent.insert(app.into(), now);
    }
    sent.get(app).is_some_and(|&last| (now - last).as_secs_f64() < MUTED_AFTER)
}

#[cfg(any(windows, test))]
type Sources = Vec<(String, bool)>;

/// The film apps whose player Windows shows, and all the others. One without a player can't say what it does: its
/// option may be off. Then it's heard from its sound, like any other app.
#[cfg(any(windows, test))]
fn films_apart(sources: Sources, is_film: &dyn Fn(&str) -> bool, has_player: &dyn Fn(&str) -> bool) -> (Sources, Sources) {
    sources.into_iter().partition(|(app, _)| is_film(app) && has_player(app))
}

/// A film app whose player came or went is heard in another way from now on: what it played before doesn't count as
/// a video, e.g. the end of a song while Media Player closes. `with_player`: the film apps that had one the last time.
#[cfg(any(windows, test))]
fn start_again<'a>(
    with_player: &mut BTreeSet<String>,
    films: &Sources,
    programs: impl Iterator<Item = (u32, &'a str)>,
    heard: &mut HashMap<u32, Stretch>,
    now: Instant,
) {
    let have_one: BTreeSet<String> = films.iter().map(|(app, _)| app.clone()).collect();
    let moved = &*with_player ^ &have_one;
    *with_player = have_one;
    if moved.is_empty() {
        return;
    }
    for (process, _) in programs.filter(|(_, id)| moved.iter().any(|app| same_app(app, id))) {
        if let Some(stretch) = heard.get_mut(&process) {
            *stretch = Stretch::new(now);
        }
    }
}

/// The films on Windows: their app says when one plays, so its sound isn't judged. Muted, it counts as over, like
/// any other sound.
#[cfg(any(windows, test))]
fn films_now(
    films: &[(String, bool)],
    plays: &dyn Fn(&str) -> bool,
    silence: &dyn Fn(&str) -> Option<f64>,
    sounding: &mut HashSet<String>,
) -> BTreeSet<Source> {
    let playing: Vec<&String> = films.iter().map(|(app, _)| app).filter(|app| plays(app)).collect();
    sounding.extend(playing.iter().copied().cloned());
    playing.into_iter().filter(|app| silence(app).is_none_or(|silence| silence < MUTED_AFTER)).map(|app| (app.clone(), Activity::Sound)).collect()
}

/// Only when the reason changes: this runs ten times a second.
fn log_unheard(unheard: &Unheard, before: &mut HashMap<String, &'static str>) {
    for (app, (kind, details)) in unheard {
        if before.get(app) != Some(kind) {
            log!("{app} plays but doesn't count: {details}");
        }
    }
    *before = unheard.iter().map(|(app, (kind, _))| (app.clone(), *kind)).collect();
}

/// What changed since the last time we looked. The stops come first, so an app that starts in the
/// same moment isn't followed by the resume of what it paused.
fn changes(before: &BTreeSet<Source>, now: &BTreeSet<Source>, sounding: &HashSet<String>) -> Vec<Heard> {
    let stopped = before.difference(now).map(|source| {
        let why = match source {
            (_, Activity::Call) => Silence::CallEnded,
            (app, Activity::Sound) if sounding.contains(app) => Silence::Muted,
            _ => Silence::Ended,
        };
        Heard::Stopped(source.clone(), why)
    });
    stopped.chain(now.difference(before).cloned().map(Heard::Started)).collect()
}

/// The same call rings and then goes on, so for `changes` it is one. But what you play while it rings must pause
/// when you answer: the answer is a start of its own. `rang` and `rings`: the apps whose call you haven't
/// answered, the last time we looked and now.
#[cfg(any(target_os = "macos", test))]
fn answers(changes: Vec<Heard>, rang: &BTreeSet<String>, rings: &BTreeSet<String>, now: &BTreeSet<Source>) -> Vec<Heard> {
    let begins = |heard| match heard {
        Heard::Started((app, Activity::Call)) if rings.contains(&app) => Heard::Rings((app, Activity::Call)),
        other => other,
    };
    let answered = rang.difference(rings).map(|app| (app.clone(), Activity::Call)).filter(|call| now.contains(call));
    changes.into_iter().map(begins).chain(answered.map(Heard::Started)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(list: &[(&str, Activity)]) -> BTreeSet<Source> {
        list.iter().map(|&(app, activity)| (app.to_string(), activity)).collect()
    }

    fn started(app: &str, activity: Activity) -> Heard {
        Heard::Started((app.into(), activity))
    }

    fn stopped(app: &str, activity: Activity, why: Silence) -> Heard {
        Heard::Stopped((app.into(), activity), why)
    }

    #[test]
    fn every_silence_has_its_reason() {
        let why = |activity, sounding: &[&str]| {
            let sounding = sounding.iter().map(|app| app.to_string()).collect();
            changes(&apps(&[("film", activity)]), &apps(&[]), &sounding)
        };
        let sound = |why| vec![stopped("film", Activity::Sound, why)];
        assert_eq!(why(Activity::Sound, &["film"]), sound(Silence::Muted));
        assert_eq!(why(Activity::Sound, &[]), sound(Silence::Ended));
        assert_eq!(why(Activity::Sound, &["another app"]), sound(Silence::Ended));
        assert_eq!(why(Activity::Call, &[]), [stopped("film", Activity::Call, Silence::CallEnded)]);
    }

    #[test]
    fn a_call_is_noticed_during_a_film() {
        let film = apps(&[("film", Activity::Sound)]);
        let both = apps(&[("film", Activity::Sound), ("call", Activity::Call)]);
        let none = HashSet::new();
        assert_eq!(changes(&film, &both, &none), [started("call", Activity::Call)]);
        assert_eq!(changes(&both, &both, &none), []);
        assert_eq!(changes(&both, &film, &none), [stopped("call", Activity::Call, Silence::CallEnded)]);
    }

    #[test]
    fn a_video_is_noticed_in_the_app_of_the_call() {
        let call = apps(&[("discord", Activity::Call)]);
        let both = apps(&[("discord", Activity::Call), ("discord", Activity::Sound)]);
        assert_eq!(changes(&call, &both, &HashSet::new()), [started("discord", Activity::Sound)]);
    }

    /// A film that has kept the screen on, looked at every 100 ms for `secs` while it goes on sending sound.
    /// How long until it counts as over, None if it doesn't.
    fn over_after(secs: u64, silence: impl Fn(f64) -> Option<f64>, plays: Option<bool>) -> Option<f64> {
        let start = Instant::now();
        let mut film = video(None, start, true, silence(0.0), || plays);
        for tick in 1..secs * 10 {
            let time = Duration::from_millis(tick * 100);
            film = video(film, start + time, false, silence(time.as_secs_f64()), || plays);
            if film.is_none_or(|film| film.over) {
                return Some(time.as_secs_f64());
            }
        }
        None
    }

    const UNKNOWN: fn(f64) -> Option<f64> = |_| None;
    const REAL_SOUND: fn(f64) -> Option<f64> = |_| Some(0.0);
    const ZEROS: fn(f64) -> Option<f64> = Some;

    #[test]
    fn a_message_sound_is_not_a_video() {
        assert_eq!(video(None, Instant::now(), false, Some(0.0), || None), None);
        assert_eq!(video(None, Instant::now(), false, None, || Some(true)), None, "music in QuickTime");
    }

    #[test]
    fn a_video_goes_on_without_the_screen_until_it_goes_quiet() {
        assert_eq!(over_after(60, REAL_SOUND, None), None, "you only hid it");
        let paused = over_after(60, |time| Some((time - 5.0).max(0.0)), None);
        assert_eq!(paused, Some(7.0), "hidden, then paused: 2 s of zeros");
        let film = video(None, Instant::now(), true, Some(60.0), || None);
        assert!(!film.unwrap().over, "muted or silent, but still there");
    }

    #[test]
    fn a_voice_message_is_over_when_the_screen_and_the_sound_go_together() {
        assert_eq!(over_after(60, ZEROS, None), Some(0.5));
    }

    #[test]
    fn without_the_permission_a_paused_film_is_over_when_it_has_left_the_screen_for_a_while() {
        assert_eq!(over_after(60, UNKNOWN, None), Some(10.0));
    }

    #[test]
    fn a_film_that_says_whether_it_plays_is_believed() {
        assert_eq!(over_after(60, UNKNOWN, Some(true)), None, "hidden, but it plays");
        assert_eq!(over_after(60, UNKNOWN, Some(false)), Some(0.1));
        assert_eq!(over_after(60, |time| Some(time * 0.9), Some(true)), None, "hidden and muted");
    }

    #[test]
    fn a_paused_film_that_goes_on_sending_sound_is_noticed_when_it_plays_again() {
        let now = Instant::now();
        let paused = Some(Video { screen: now, over: true });
        let later = now + Duration::from_secs(60);
        assert!(video(paused, later, false, None, || None).unwrap().over, "still paused");
        assert!(video(paused, later, false, None, || Some(false)).unwrap().over);
        assert!(!video(paused, later, false, None, || Some(true)).unwrap().over, "hidden: the app says it");
        assert!(!video(paused, later, true, None, || None).unwrap().over, "you see it again");
    }

    #[test]
    fn nobody_listens_to_a_paused_film_that_goes_on_sending_sound() {
        let film = [Program { key: 1, id: "quicktime".into(), sound: true, microphone: false }];
        let mut known = Known::default();
        let mut look = |screen: bool, plays: bool| {
            let mut sounding = HashSet::new();
            let ask = Ask { silence: &|_| None, plays: &|_| Some(plays), shows: &|_, _| screen, why_not: &|_| "".into() };
            let heard = heard_now(&film, &[("quicktime".into(), true)], &mut known, &mut sounding, &mut Unheard::new(), &ask);
            assert_eq!(heard.is_empty(), sounding.is_empty(), "macOS's purple dot goes with the film");
            !heard.is_empty()
        };
        assert!(look(true, true));
        assert!(look(false, true), "hidden");
        assert!(!look(false, false), "paused");
        assert!(look(false, true), "it plays again, hidden");
    }

    /// What rings each tenth of a second in `secs`. `sounds`: when macOS plays one. `shown`: what WhatsApp shows.
    fn rings(sounds: &[(f64, f64)], secs: u32, shown: impl Fn(f64) -> (Option<f64>, Vec<u32>)) -> Vec<f64> {
        let start = Instant::now() + Duration::from_secs(1000);
        let mut ringing = Ringing::default();
        let mut heard = Vec::new();
        for i in 0..secs * 10 {
            let t = f64::from(i) / 10.0;
            let sound = sounds.iter().any(|&(from, to)| (from..to).contains(&t));
            let shown = |_: &str| {
                let (screen, in_front) = shown(t);
                let screen = screen.map(|at| if at < 0.0 { start - Duration::from_secs_f64(-at) } else { start + Duration::from_secs_f64(at) });
                Shown { screen, in_front: in_front.into_iter().collect() }
            };
            if !ringing.look(start + Duration::from_millis(100) * i, sound, &["whatsapp".to_string()], shown).is_empty() {
                heard.push(t);
            }
        }
        heard
    }

    /// From when to when it rings, without a gap.
    fn stretch(rings: &[f64]) -> Option<(f64, f64)> {
        let (first, last) = (*rings.first()?, *rings.last()?);
        assert_eq!(rings.len(), ((last - first) * 10.0).round() as usize + 1, "it goes on without a gap");
        Some((first, last))
    }

    #[test]
    fn a_call_rings_until_you_decline_it() {
        let lights_the_screen = |t: f64| (t >= 1.1).then_some(1.05);
        let declined = rings(&[(1.0, 7.0)], 20, |t| (lights_the_screen(t), vec![]));
        let (from, to) = stretch(&declined).unwrap();
        assert!(from <= 1.2 && (8.5..9.1).contains(&to), "{from} {to}");
    }

    #[test]
    fn a_call_rings_also_with_the_screen_still_on_from_the_one_before() {
        let window = |t: f64| if (1.15..28.8).contains(&t) { vec![7] } else { vec![] };
        let (from, to) = stretch(&rings(&[(1.0, 28.8)], 40, |t| (Some(-600.0), window(t)))).unwrap();
        assert!(from <= 1.3 && (30.0..30.9).contains(&to), "{from} {to}");
    }

    #[test]
    fn a_call_rings_also_if_its_window_is_there_when_we_first_hear_it() {
        let calls = rings(&[(5.0, 10.0)], 20, |t| (Some(-600.0), if t >= 5.0 { vec![3, 7] } else { vec![3] }));
        assert_eq!(stretch(&calls).unwrap().0, 5.0);
    }

    #[test]
    fn a_ringtone_that_starts_again_is_the_same_call() {
        let twice = [(1.0, 28.8), (29.5, 40.0)];
        let (from, to) = stretch(&rings(&twice, 50, |t| ((t >= 1.0).then_some(1.05), vec![]))).unwrap();
        assert!(from <= 1.2 && to > 41.0, "{from} {to}");
    }

    #[test]
    fn a_message_does_not_ring() {
        assert!(rings(&[(1.0, 2.7)], 10, |_| (None, vec![])).is_empty());
        assert!(rings(&[(1.0, 10.3)], 20, |_| (None, vec![])).is_empty(), "with a long sound");
        assert!(rings(&[(1.0, 2.7)], 10, |_| (Some(-600.0), vec![])).is_empty(), "the screen is still on from before");
        assert!(rings(&[(1.0, 2.7), (3.0, 4.7)], 10, |_| (Some(-600.0), vec![3])).is_empty(), "two, and a window in front from before");
    }

    #[test]
    fn a_call_rings_also_right_after_a_message() {
        let calls = rings(&[(1.0, 2.7), (3.5, 10.0)], 20, |t| (Some(-600.0), if t >= 3.6 { vec![7] } else { vec![] }));
        assert!((3.6..3.8).contains(&stretch(&calls).unwrap().0));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_film_or_a_game_does_not_ring() {
        let sources = [("net.whatsapp.WhatsApp", true), ("com.apple.QuickTimePlayerX", true), ("game", false)];
        assert_eq!(can_ring(&sources.map(|(app, calls)| (app.to_string(), calls))), ["net.whatsapp.WhatsApp"]);
    }

    #[test]
    fn a_call_that_rang_is_over_when_you_remove_the_app() {
        let (now, mut ringing) = (Instant::now(), Ringing::default());
        let shown = |_: &str| Shown { screen: Some(now), ..Default::default() };
        assert_eq!(ringing.look(now, true, &["whatsapp".into()], shown).len(), 1);
        assert!(ringing.look(now, true, &[], shown).is_empty());
    }

    /// What we hear in each look at WhatsApp: "" silent, "rings", "answered".
    fn call_heard(looks: &[&str]) -> Vec<Heard> {
        let (mut before, mut rang) = (apps(&[]), BTreeSet::new());
        let mut heard = Vec::new();
        for &look in looks {
            let now = if look.is_empty() { apps(&[]) } else { apps(&[("whatsapp", Activity::Call)]) };
            let rings: BTreeSet<String> = if look == "rings" { ["whatsapp".to_string()].into() } else { BTreeSet::new() };
            heard.extend(answers(changes(&before, &now, &HashSet::new()), &rang, &rings, &now));
            (before, rang) = (now, rings);
        }
        heard
    }

    #[test]
    fn the_answer_to_a_call_that_rings_is_a_start_of_its_own() {
        let rings = Heard::Rings(("whatsapp".into(), Activity::Call));
        let answered = started("whatsapp", Activity::Call);
        let over = stopped("whatsapp", Activity::Call, Silence::CallEnded);
        assert_eq!(call_heard(&["", "rings", "rings", "answered", "answered", ""]), [rings.clone(), answered.clone(), over.clone()]);
        assert_eq!(call_heard(&["", "rings", ""]), [rings, over.clone()], "you declined it");
        assert_eq!(call_heard(&["", "answered", ""]), [answered, over], "you call someone");
    }

    #[test]
    fn a_message_sound_is_not_a_call() {
        assert!(!in_call(false, false, true));
    }

    #[test]
    fn a_call_survives_a_muted_microphone_and_ends_in_silence() {
        let started = in_call(false, true, true);
        let muted = in_call(started, false, true);
        assert!(started && muted);
        assert!(!in_call(muted, false, false));
    }

    /// WhatsApp is in the list for its videos and calls, the game for all its sounds.
    fn hear(known: &mut Known, programs: &[(&str, bool, bool)], video: bool, silence: f64) -> BTreeSet<Source> {
        let programs: Vec<Program> = programs
            .iter()
            .enumerate()
            .map(|(i, &(id, sound, microphone))| Program { key: i as u32, id: id.into(), sound, microphone })
            .collect();
        let sources = [("whatsapp".to_string(), true), ("game".to_string(), false)];
        let ask = Ask { silence: &|_| Some(silence), plays: &|_| None, shows: &|_, _| video, why_not: &|_| "no video".into() };
        heard_now(&programs, &sources, known, &mut HashSet::new(), &mut Unheard::new(), &ask)
    }

    #[test]
    fn only_videos_and_calls_count_in_an_app_for_those() {
        let mut known = Known::default();
        let message = [("whatsapp", true, false)];
        assert_eq!(hear(&mut known, &message, false, 0.0), apps(&[]), "a notification");
        assert_eq!(hear(&mut known, &message, true, 0.0), apps(&[("whatsapp", Activity::Sound)]), "a voice message");
        assert_eq!(hear(&mut known, &[("whatsapp", true, true)], false, 0.0), apps(&[("whatsapp", Activity::Call), ("whatsapp", Activity::Sound)]), "a call after a video that went on");
    }

    /// A sound from each second to the other; true if it's a video one moment after the last one.
    fn is_video(sounds: &[(f64, f64)]) -> bool {
        let (start, at) = (Instant::now(), Duration::from_secs_f64);
        let mut stretch = Stretch::new(start + at(sounds[0].0));
        for &(from, to) in sounds {
            for i in 0..=((to - from) * 10.0).round() as u32 {
                stretch.hears(start + at(from) + Duration::from_millis(100) * i);
            }
        }
        stretch.is_video(stretch.last + Duration::from_millis(100))
    }

    #[test]
    fn on_windows_a_long_sound_is_a_video_and_a_notification_is_not() {
        assert!(!is_video(&[(0.0, 2.0)]), "a notification");
        assert!(!is_video(&[(0.0, 1.0), (2.0, 3.0), (4.0, 5.0), (6.0, 7.0)]), "many notifications");
        assert!(is_video(&[(0.0, 3.5)]), "a voice message");
        assert!(is_video(&[(0.0, 1.0), (1.3, 3.5)]), "a breath in a voice message");
        assert!(is_video(&[(0.0, 4.0), (5.5, 5.6)]), "a silent moment in a video");
        assert!(!is_video(&[(0.0, 4.0), (6.5, 7.5)]), "a notification after a video");
    }

    /// What happens with these sounds in an app and a video paused in the browser, which comes back `wait`
    /// seconds after the app stops. `closes`: Windows doesn't list the app while it's silent.
    fn what_happens(sounds: &[(f64, f64)], closes: bool, wait: f64) -> Vec<(&'static str, f64)> {
        let start = Instant::now();
        let (mut stretch, mut playing, mut timer) = (None::<Stretch>, false, None);
        let mut happened = Vec::new();
        for i in 0..400 {
            let (t, now) = (f64::from(i) / 10.0, start + Duration::from_millis(100) * i);
            let sounds_now = sounds.iter().any(|&(from, to)| (from..to).contains(&t));
            if sounds_now {
                stretch.get_or_insert_with(|| Stretch::new(now)).hears(now);
            }
            stretch = stretch.filter(|stretch| !closes || !stretch.is_over(now));
            let plays = (sounds_now || !closes) && stretch.is_some_and(|stretch| stretch.is_video(now));
            if plays != playing {
                playing = plays;
                happened.push((if plays { "started" } else { "stopped" }, t));
                timer = (!plays).then_some(t + wait);
            }
            let holds = stretch.is_some_and(|stretch| stretch.is_too_short_to_tell(now));
            if timer.is_some_and(|at| t >= at) && !holds {
                timer = None;
                happened.push(("browser plays", t));
            }
        }
        happened
    }

    #[test]
    fn on_windows_nothing_plays_over_a_video_after_a_silent_moment_in_it() {
        let names = |happened: Vec<(&'static str, f64)>| happened.into_iter().map(|(what, _)| what).collect::<Vec<_>>();
        let goes_on = ["started", "stopped", "started", "stopped", "browser plays"];
        assert_eq!(names(what_happens(&[(0.0, 10.0), (12.3, 20.0)], false, 2.0)), goes_on);
        // New headphones: Windows closes the sound and opens it again
        let headphones = what_happens(&[(0.0, 10.0), (10.4, 20.0)], true, 2.0);
        assert!(headphones[2].1 < 10.5, "it counts again at once: {headphones:?}");
        assert_eq!(names(headphones), goes_on);
    }

    #[test]
    fn on_windows_a_notification_after_a_video_only_makes_the_browser_wait_for_its_end() {
        let happened = what_happens(&[(0.0, 4.0), (6.5, 8.5)], false, 2.0);
        assert_eq!(happened.iter().map(|(what, _)| *what).collect::<Vec<_>>(), ["started", "stopped", "browser plays"]);
        assert!((8.5..9.5).contains(&happened[2].1), "{happened:?}");
    }

    #[test]
    fn on_windows_what_an_added_app_is_does_not_depend_on_when_you_add_it() {
        let start = Instant::now();
        let at = |secs: f64| start + Duration::from_secs_f64(secs);
        let after = |sound_for: u32| {
            let mut stretch = Stretch::new(start);
            (0..=sound_for * 10).for_each(|i| stretch.hears(at(f64::from(i) / 10.0)));
            stretch
        };
        assert_eq!(after(1).plays_videos(at(1.0)), None, "not in the list yet");
        assert_eq!(after(1).plays_videos(at(2.0)), Some(false), "it was a notification");
        assert_eq!(after(4).plays_videos(at(4.0)), Some(true));
        assert_eq!(after(4).plays_videos(at(9.0)), Some(true), "also in a silent moment");
    }

    #[test]
    fn on_windows_the_match_after_the_launcher_is_the_same_game() {
        use crate::state::PlayingApps;
        let game = ("league of legends.exe".to_string(), Activity::Sound);
        let after = |programs: &[&[u32]]| {
            let mut open = OpenGame::look(None, [10].into()); // the launcher
            let mut playing = PlayingApps::default();
            playing.started(&game, open.as_ref().map(|game| game.pid as i32));
            playing.stopped(&game); // it loads
            for programs in programs {
                open = OpenGame::look(open, programs.iter().copied().collect());
            }
            playing.started(&game, open.as_ref().map(|game| game.pid as i32))
        };
        assert!(after(&[&[5, 10]]).is_none(), "the match");
        assert!(after(&[&[5, 10], &[5], &[5, 12]]).is_none(), "the launcher closes during the match and comes back");
        assert!(after(&[&[], &[12]]).is_some(), "closed and opened again");
        assert!(after(&[&[12]]).is_some(), "the same, between two looks");
    }

    #[test]
    fn on_windows_a_voice_in_a_call_is_not_a_video() {
        let talks = [Program { key: 1, id: "whatsapp".into(), sound: true, microphone: true }];
        let ask = Ask { silence: &|_| Some(0.0), plays: &|_| None, shows: &|_, in_call| !in_call, why_not: &|_| "in a call".into() };
        let heard = heard_now(&talks, &[("whatsapp".into(), true)], &mut Known::default(), &mut HashSet::new(), &mut Unheard::new(), &ask);
        assert_eq!(heard, apps(&[("whatsapp", Activity::Call)]));
    }

    #[test]
    fn every_sound_of_a_game_counts_and_its_microphone_is_not_a_call() {
        let game = apps(&[("game", Activity::Sound)]);
        assert_eq!(hear(&mut Known::default(), &[("game", true, false)], false, 0.0), game);
        assert_eq!(hear(&mut Known::default(), &[("game", true, true)], false, 0.0), game);
        assert_eq!(hear(&mut Known::default(), &[("game", true, false)], false, 2.0), apps(&[]), "muted");
    }

    #[test]
    fn on_windows_a_film_counts_while_its_app_says_it_plays() {
        let hear = |plays: bool, silence: f64| {
            let mut sounding = HashSet::new();
            (films_now(&[("film".into(), true)], &|_| plays, &|_| Some(silence), &mut sounding), sounding)
        };
        let film = apps(&[("film", Activity::Sound)]);
        assert_eq!(hear(true, 0.0).0, film);
        let (paused, sounding) = hear(false, 0.0);
        assert_eq!(changes(&film, &paused, &sounding), [stopped("film", Activity::Sound, Silence::Ended)]);
        let (muted, sounding) = hear(true, 2.0);
        assert_eq!(changes(&film, &muted, &sounding), [stopped("film", Activity::Sound, Silence::Muted)]);
    }

    #[test]
    fn on_windows_a_video_without_an_audio_track_is_not_a_sound() {
        let start = Instant::now();
        let mut sent = Sent::new();
        let mut at = |ms: u64, plays: bool, sends: bool| {
            film_sounds("film", plays, sends, &mut sent, start + Duration::from_millis(ms))
        };
        assert!(!at(0, true, false) && !at(60_000, true, false), "it plays, but has no sound");
        assert!(at(61_000, true, true), "the next one has");
        assert!(at(62_500, true, false), "new headphones");
        assert!(!at(63_500, true, false));
        assert!(at(64_000, true, true) && !at(64_100, false, true), "paused");
        assert!(!at(64_200, true, false), "and then one without sound");
    }

    #[test]
    fn a_film_app_without_a_player_in_windows_is_heard_like_the_others() {
        let sources: Vec<_> = ["pot", "media player", "zoom"].map(|app| (app.to_string(), true)).into();
        let is_film = |app: &str| app != "zoom";
        let (films, others) = films_apart(sources, &is_film, &|app| app == "media player");
        assert_eq!(films, [("media player".to_string(), true)]);
        assert_eq!(others, [("pot".to_string(), true), ("zoom".to_string(), true)], "you switched its player off");
    }

    /// 20 s of sound from a film app, looked at every 100 ms. `has_player`: whether Windows shows its player then.
    /// When it starts to count as a video, in seconds.
    fn videos_without_a_player(has_player: impl Fn(f64) -> bool) -> Vec<f64> {
        let start = Instant::now();
        let app = "microsoft.media.player.exe";
        let programs = [Program { key: 1, id: app.into(), sound: true, microphone: false }];
        let (mut heard, mut with_player) = (HashMap::from([(1, Stretch::new(start))]), BTreeSet::new());
        let (mut known, mut before, mut videos) = (Known::default(), BTreeSet::new(), Vec::new());
        for i in 0..200 {
            let (t, now) = (f64::from(i) / 10.0, start + Duration::from_millis(100) * i);
            heard.get_mut(&1).unwrap().hears(now);
            let (films, sources) = films_apart(vec![(app.into(), true)], &|_| true, &|_| has_player(t));
            start_again(&mut with_player, &films, programs.iter().map(|program| (program.key, program.id.as_str())), &mut heard, now);
            let ask = Ask {
                silence: &|_| Some(0.0),
                plays: &|_| None,
                shows: &|process, in_call| !in_call && heard[&process].is_video(now),
                why_not: &|_| String::new(),
            };
            let active = heard_now(&programs, &sources, &mut known, &mut HashSet::new(), &mut Unheard::new(), &ask);
            videos.extend(changes(&before, &active, &HashSet::new()).contains(&started(app, Activity::Sound)).then_some(t));
            before = active;
        }
        videos
    }

    #[test]
    fn on_windows_the_end_of_a_song_is_not_a_video_when_its_player_goes_away() {
        let none: [f64; 0] = [];
        assert_eq!(videos_without_a_player(|t| t < 18.0), none, "you close Media Player");
        assert_eq!(videos_without_a_player(|t| !(10.0..12.0).contains(&t)), none, "its player goes and comes back");
        // Without a player from the start it's heard like any other app
        assert_eq!(videos_without_a_player(|_| false), [3.0]);
    }

    #[test]
    fn an_app_that_is_not_in_the_list_touches_nothing() {
        assert_eq!(hear(&mut Known::default(), &[("zoom", true, true)], true, 0.0), apps(&[]));
    }
}
