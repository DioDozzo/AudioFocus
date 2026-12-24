use crate::apps::{AppEntry, Role};
use crate::films::Film;
use crate::music::Player;
use std::collections::{BTreeMap, BTreeSet};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, PartialEq)]
pub enum DelayFeel {
    Instant,
    Short,
    Medium,
    Long,
}
impl DelayFeel {
    pub fn secs(self) -> u64 {
        match self {
            DelayFeel::Instant => 0,
            DelayFeel::Short => 2,
            DelayFeel::Medium => 4,
            DelayFeel::Long => 8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DelayFeel::Instant => "Instant",
            DelayFeel::Short => "Short",
            DelayFeel::Medium => "Medium",
            DelayFeel::Long => "Long",
        }
    }
}

/// The colors of the settings window.
#[derive(Clone, Copy, PartialEq)]
pub enum Theme {
    /// Dark or light, as macOS is
    System,
    Dark,
    Light,
    /// The colors AudioFocus had before the themes, with the grooves of the record behind
    Vinyl,
}
impl Theme {
    pub fn label(self) -> &'static str {
        match self {
            Theme::System => "system",
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::Vinyl => "vinyl",
        }
    }

    pub fn from_label(s: &str) -> Theme {
        match s {
            "system" => Theme::System,
            "light" => Theme::Light,
            // And what it was called while we were trying a few
            // And the green themes there were for a while
            "vinyl" | "green" | "green2" | "green3" | "green3-see-through" | "icon" => Theme::Vinyl,
            _ => Theme::Dark,
        }
    }
}

pub struct AppState {
    pub enabled: bool,
    /// The music app or the film to resume, only if it was the last sound we paused: when another sound
    /// is paused after it, it stays paused for good.
    pub paused: Option<Held>,
    /// When we paused it. Not an Instant: that one stops while the Mac sleeps.
    pub paused_at: SystemTime,
    /// When a call began to ring that you haven't answered, if nothing else has started since: what we paused from
    /// then on was for it.
    pub ring: Option<SystemTime>,
    /// The films we paused, and when. Not anymore once they play again.
    pub films_paused: HashMap<&'static str, Instant>,
    /// The apps that haven't answered our pause yet, and which try is the last one (pausing.rs). They still
    /// play, so when the sound that paused them ends there is nothing to resume.
    pub pausing: HashMap<&'static str, u64>,
    /// When you last started a music app: a video a browser pauses right after that was paused for it.
    pub music_started: Option<Instant>,
    /// A video is paused because you started the music over it, and since when: it comes back when
    /// you stop the music.
    pub video_under_music: Option<SystemTime>,
    /// The number of the last order that paused a video you could hear, in any browser. Only what that order
    /// paused comes back.
    pub last_hold: u64,
    /// Our last command to each app, to tell our own pauses and resumes from yours.
    pub commands: HashMap<Player, Command>,
    pub resume_after_pause: DelayFeel,
    pub after_video_ends: DelayFeel,
    pub resume_on_mute: bool,
    pub resume_media: bool,
    /// Only on macOS: a call that rings pauses the rest already, not only when you answer
    pub pause_on_ring: bool,
    pub fade_in: bool,
    /// What we paused more than these minutes ago doesn't start again by itself. 0: it always does
    pub forget_after: u16,
    /// Spotify stopped because you started Apple Music (or the other way round): give it back
    /// when you stop the second one.
    pub resume_previous_music: bool,
    /// The settings window: everything on one page in two columns, instead of three tabs
    pub two_columns: bool,
    pub theme: Theme,
    /// How see-through the settings window is: 0 is a solid color, 50 the theme as designed, 100 only glass
    pub transparency: u8,
    /// Text size in the settings window, in percent. None until you choose one: then it's the computer's
    pub text_size: Option<u8>,
    pub apps: Vec<AppEntry>,
    /// By browser: the version of the extension that last connected from it, "" if it didn't say
    pub extensions: BTreeMap<String, String>,
    pub volumes: Vec<crate::settings::AppVolume>,
    /// Only on Windows: what you chose last, for when an installer takes it away (login_windows.rs)
    pub open_at_login: bool,
    /// The signature of the build whose audio permission worked last (volume.rs): that build also listens to
    /// apps, to notice when one is muted. Before, only lowering a volume asks for it.
    pub audio_allowed_for: Option<String>,
    pub playing: PlayingApps,
}

/// What AudioFocus paused and may play again.
#[derive(Clone, Copy, PartialEq)]
pub enum Held {
    Music(Player),
    Film(&'static Film),
}

impl Held {
    /// The bundle ID of its app
    pub fn id(self) -> &'static str {
        match self {
            Held::Music(player) => player.bundle_id(),
            Held::Film(film) => film.id,
        }
    }

    pub fn pause_within(self, limit: Duration) -> Told {
        match self {
            Held::Music(player) => player.pause_within(limit),
            Held::Film(film) => film.pause_within(limit),
        }
    }

    pub fn plays(self) -> bool {
        match self {
            Held::Music(player) => player.is_playing(),
            Held::Film(film) => film.plays_now(),
        }
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Held::Music(player) => write!(f, "{player:?}"),
            Held::Film(film) => write!(f, "the film in {}", film.id),
        }
    }
}

/// What an app is doing. Apart, because a video that starts in the app of your call is a new sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Activity {
    Call,
    /// A video, or everything it plays for a `Role::Sound` app
    Sound,
}

/// The bundle ID of a listed app, and what it's doing
pub type Source = (String, Activity);

/// What the listed apps are doing now, and which of it delays the return of the last sound we paused.
/// What was already playing next to that sound doesn't: you get back what you had before.
#[derive(Default)]
pub struct PlayingApps {
    now: BTreeMap<Source, Playing>,
    /// Playing next to the last sound we paused
    alongside: BTreeSet<Source>,
    /// When the last one started, and the ones playing before it
    last_start: Option<(Instant, BTreeSet<Source>)>,
    /// Sounds that stopped and may only be in a silent moment. Empty once other music or another video
    /// starts: then the same app playing again is a new sound.
    quiet: BTreeMap<Source, Quiet>,
}

#[derive(Debug, Clone, Copy)]
struct Playing {
    since: Instant,
    /// The program that plays it, None if unknown
    pid: Option<i32>,
    /// The camera or the shared screen of a call
    of_a_call: bool,
}

struct Quiet {
    at: Instant,
    was: Playing,
    alongside: bool,
}

/// A game that loads or a silent scene: after a silence this short the same sound goes on.
const SILENT_MOMENT: Duration = Duration::from_secs(30);

/// Shorter than this it was a voice message or a clip, and no next episode is coming.
const SHORT_SOUND: Duration = Duration::from_secs(5 * 60);

/// Music paused longer than this stays paused: you aren't listening to it anymore.
pub const MINUTE: Duration = Duration::from_secs(60);

/// True if what we paused this long ago must not come back anymore.
pub fn too_long_ago(paused: SystemTime, forget_after: u16) -> bool {
    forget_after > 0 && paused.elapsed().is_ok_and(|time| time >= MINUTE * u32::from(forget_after))
}

/// The browsers say they paused a video right after we ask, but we may read it late: pausing a music
/// app takes seconds. Too long is harmless: that video only waits for one app more.
const VIDEO_HELD_WITHIN: Duration = Duration::from_secs(10);

impl PlayingApps {
    /// Returns what was already playing, or None if it isn't a new sound: the same program goes on
    /// after a silent moment, so what plays next to it is there because you wanted it.
    pub fn started(&mut self, source: &Source, pid: Option<i32>) -> Option<BTreeSet<Source>> {
        if let Some(quiet) = self.quiet.remove(source)
            && quiet.at.elapsed() < SILENT_MOMENT
            && quiet.was.pid == pid
        {
            self.now.insert(source.clone(), quiet.was);
            if quiet.alongside {
                self.alongside.insert(source.clone());
            }
            return None;
        }
        // It's a new sound now, even if it was there before: everything waits for its end
        self.alongside.remove(source);
        self.now.remove(source);
        let before = self.now();
        let (app, activity) = source;
        let of_a_call = *activity == Activity::Sound && self.now.contains_key(&(app.clone(), Activity::Call));
        // Ringing, a call may show its video before it uses the microphone
        if *activity == Activity::Call
            && let Some(video) = self.now.get_mut(&(app.clone(), Activity::Sound))
        {
            video.of_a_call = true;
        }
        self.now.insert(source.clone(), Playing { since: Instant::now(), pid, of_a_call });
        self.last_start = Some((Instant::now(), before.clone()));
        Some(before)
    }

    /// A film sends sound but doesn't play: the sound after its pause. Nothing waits for it.
    pub fn not_playing(&mut self, source: &Source, pid: Option<i32>) {
        let was = self.quiet.remove(source).map(|quiet| quiet.was);
        self.now.insert(source.clone(), was.unwrap_or(Playing { since: Instant::now(), pid, of_a_call: false }));
        self.alongside.insert(source.clone());
    }

    /// The app says it plays again: a new sound, not the same one after a silent moment.
    pub fn plays_again(&mut self, source: &Source) {
        self.quiet.remove(source);
    }

    /// None if what we paused wasn't waiting for it, otherwise whether it was short.
    pub fn stopped(&mut self, source: &Source) -> Option<bool> {
        let was = self.now.remove(source);
        let alongside = self.alongside.remove(source);
        let short = was.is_none_or(|was| was.of_a_call || was.since.elapsed() < SHORT_SOUND);
        if let Some(was) = was
            && source.1 == Activity::Sound
        {
            self.quiet.insert(source.clone(), Quiet { at: Instant::now(), was, alongside });
        }
        (!alongside).then_some(short)
    }

    /// Some music or a video in a browser starts, whoever started it.
    pub fn another_sound(&mut self) {
        self.quiet.clear();
    }

    pub fn now(&self) -> BTreeSet<Source> {
        self.now.keys().cloned().collect()
    }

    pub fn in_call(&self) -> bool {
        self.now.keys().any(|(_, activity)| *activity == Activity::Call)
    }

    /// The apps playing before whatever made a browser pause a video: an app that just started, or
    /// another video. The browser doesn't say which.
    pub fn before_video_held(&self) -> BTreeSet<Source> {
        match &self.last_start {
            Some((at, before)) if at.elapsed() < VIDEO_HELD_WITHIN => before.clone(),
            _ => self.now(),
        }
    }

    /// We paused a sound that was playing next to these apps.
    pub fn paused_next_to(&mut self, apps: BTreeSet<Source>) {
        self.alongside = apps;
    }

    /// True if the last sound we paused must still wait.
    pub fn delay_resume(&self) -> bool {
        !self.now.keys().all(|source| self.alongside.contains(source))
    }
}

/// How a command to a music or film app went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    Done,
    /// It said no, e.g. you told macOS not to let AudioFocus control it
    Failed,
    /// No answer in time: it may still have arrived
    NoAnswer,
}

/// How long we wait for an app to answer. macOS waits 2 minutes, e.g. while the app is still
/// opening (measured on 19 Dec: 120 s for Spotify): meanwhile no music app could be paused or resumed,
/// and at the end the answer was "not playing", so a film played over the music.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy)]
pub enum Command {
    Paused(Instant),
    Resumed(Instant),
}

/// A music app that starts later than this after our "play" was started by you.
const RESUME_SEEN_WITHIN: Duration = Duration::from_secs(10);

impl AppState {
    /// False if you switched this app off or removed it in the settings window.
    pub fn app_on(&self, id: &str) -> bool {
        self.apps.iter().find(|a| a.id == id).is_some_and(|a| a.enabled)
    }

    /// During a call nothing comes back by itself: only what another call paused while it rang, if you didn't answer.
    /// Forgets the rest. Returns when it began to ring, None if nothing may come back.
    pub fn keep_what_a_ring_paused(&mut self) -> Option<SystemTime> {
        if self.ring.is_none_or(|ring| self.paused_at < ring) {
            self.paused = None;
        }
        self.ring
    }

    /// The apps whose sound pauses the rest: (bundle ID, only its videos and calls).
    pub fn sound_sources(&self) -> Vec<(String, bool)> {
        self.apps
            .iter()
            .filter(|a| a.enabled && a.role != Role::Music)
            .map(|a| (a.id.clone(), a.role == Role::Call))
            .collect()
    }

    /// A music app started or stopped: was it us? `asked_at` is when we asked the app: an answer
    /// older than our command says nothing about you, so we keep waiting for the next one.
    pub fn was_us(&mut self, player: Player, started: bool, asked_at: Instant) -> bool {
        let Some(command) = self.commands.remove(&player) else {
            return false;
        };
        let (wanted, at) = match command {
            Command::Paused(at) => (false, at),
            Command::Resumed(at) => (true, at),
        };
        if started != wanted {
            if at >= asked_at {
                self.commands.insert(player, command);
                return true;
            }
            return false;
        }
        !started || at.elapsed() < RESUME_SEEN_WITHIN
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Browser {
    pub name: String,
    /// The extension's version: one older than 0.2.4 never says it
    pub version: Option<String>,
}

/// What the threads of the app share.
#[derive(Clone)]
pub struct Hub {
    pub ui: tauri::AppHandle,
    /// Connected browsers, by connection number
    pub browsers: Arc<Mutex<BTreeMap<u64, Browser>>>,
    pub state: Arc<Mutex<AppState>>,
    /// Held while we pause or resume the music apps, which can take seconds (only asking if they
    /// play doesn't need it). Always taken before `state`, and `state` is never held meanwhile:
    /// the menu and the window need it at once.
    pub music: Arc<Mutex<()>>,
    /// Changed by every new timer and by what cancels one (e.g. a sound that starts): an older
    /// timer then leaves the music alone.
    pub grace_id: Arc<AtomicU64>,
    /// How many times a browser answered that it has nothing to resume.
    pub nothing_to_resume: Arc<AtomicUsize>,
    pub clients: crate::ipc::Clients,
}

impl Hub {
    pub fn changed(&self) {
        use tauri::Emitter;
        let _ = self.ui.emit("changed", ());
    }

    pub fn many_browsers(&self) -> bool {
        self.browsers.lock().unwrap().len() > 1
    }

    /// Returns how many browsers are connected.
    pub fn tell_browsers(&self, json: &str) -> usize {
        crate::ipc::send_to_extensions(&self.clients, json)
    }

    /// So the extension pauses other tabs only while AudioFocus is on. While it's closed the bridge says it's off.
    pub fn tell_browsers_if_on(&self) {
        let on = self.state.lock().unwrap().enabled;
        self.tell_browsers(&format!(r#"{{"type":"enabled","on":{on}}}"#));
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const P: Player = Player::AppleMusic;

    pub fn state_after(command: Option<Command>) -> AppState {
        AppState {
            enabled: true,
            paused: None,
            paused_at: SystemTime::now(),
            ring: None,
            films_paused: Default::default(),
            pausing: Default::default(),
            music_started: None,
            video_under_music: None,
            last_hold: 0,
            commands: command.map(|c| (P, c)).into_iter().collect(),
            resume_after_pause: DelayFeel::Short,
            after_video_ends: DelayFeel::Long,
            resume_on_mute: true,
            resume_media: true,
            pause_on_ring: true,
            fade_in: false,
            forget_after: 30,
            resume_previous_music: true,
            two_columns: false,
            theme: Theme::Dark,
            transparency: 50,
            text_size: None,
            apps: Vec::new(),
            extensions: Default::default(),
            volumes: Vec::new(),
            open_at_login: false,
            audio_allowed_for: None,
            playing: PlayingApps::default(),
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_game_counts_with_all_its_sounds_and_its_microphone_is_no_call() {
        use crate::settings::AddedApp;
        let mut state = state_after(None);
        let added = [AddedApp { id: "com.ea.mac.thesims4".into(), name: "The Sims 4".into(), role: Role::Call }];
        state.apps = crate::apps::all(&[], &added, &[]);
        // false: not "only its videos and calls", so a voice chat doesn't make a call
        assert!(state.sound_sources().contains(&("com.ea.mac.thesims4".to_string(), false)));
    }

    const APP: Option<i32> = Some(1);

    fn film() -> Source {
        ("film".into(), Activity::Sound)
    }

    fn call() -> Source {
        ("call".into(), Activity::Call)
    }

    #[test]
    fn music_returns_after_a_call_while_the_film_goes_on() {
        let mut playing = PlayingApps::default();
        playing.started(&film(), APP); // you start the music during it
        let before = playing.started(&call(), APP).unwrap();
        playing.paused_next_to(before);
        assert!(playing.delay_resume());
        assert!(playing.stopped(&call()).is_some());
        assert!(!playing.delay_resume());
        assert!(playing.stopped(&film()).is_none(), "nothing waits for the film");
    }

    #[test]
    fn music_paused_by_the_film_waits_for_it_and_for_the_call() {
        let mut playing = PlayingApps::default();
        let before = playing.started(&film(), APP).unwrap();
        playing.paused_next_to(before);
        playing.started(&call(), APP); // nothing left to pause
        assert!(playing.stopped(&call()).is_some());
        assert!(playing.delay_resume());
        assert!(playing.stopped(&film()).is_some());
        assert!(!playing.delay_resume());
    }

    #[test]
    fn two_apps_starting_together_both_delay_the_music() {
        let mut playing = PlayingApps::default();
        let before = playing.started(&film(), APP).unwrap();
        playing.paused_next_to(before);
        playing.started(&call(), APP);
        playing.stopped(&film());
        assert!(playing.delay_resume());
    }

    #[test]
    fn a_video_held_by_a_call_comes_back_during_the_film() {
        let mut playing = PlayingApps::default();
        playing.started(&film(), APP);
        playing.started(&call(), APP);
        playing.paused_next_to(playing.before_video_held());
        assert!(playing.delay_resume());
        playing.stopped(&call());
        assert!(!playing.delay_resume());
    }

    /// A film with the music you started during it, then `pause` without sound.
    fn film_gone_quiet(pause: Duration) -> PlayingApps {
        let mut playing = PlayingApps::default();
        playing.started(&film(), APP);
        playing.paused_next_to(playing.now()); // a call paused that music
        playing.stopped(&film());
        playing.quiet.get_mut(&film()).unwrap().at = Instant::now().checked_sub(pause).unwrap();
        playing
    }

    #[test]
    fn after_a_silent_moment_the_same_sound_goes_on() {
        let mut playing = film_gone_quiet(Duration::from_secs(5));
        assert!(playing.started(&film(), APP).is_none());
        assert!(!playing.delay_resume(), "the music still doesn't wait for it");
    }

    #[test]
    fn it_is_a_new_sound_after_a_long_silence_or_if_you_opened_the_app_again() {
        assert!(film_gone_quiet(Duration::from_secs(31)).started(&film(), APP).is_some());
        assert!(film_gone_quiet(Duration::from_secs(5)).started(&film(), Some(2)).is_some());
    }

    #[test]
    fn a_film_that_says_it_plays_is_a_new_sound_even_after_a_silent_moment() {
        let mut playing = film_gone_quiet(Duration::from_secs(5));
        playing.plays_again(&film());
        assert!(playing.started(&film(), APP).is_some());
    }

    #[test]
    fn the_sound_after_a_film_pause_makes_nothing_wait() {
        let mut playing = PlayingApps::default();
        playing.started(&call(), APP);
        playing.not_playing(&film(), APP);
        playing.stopped(&call());
        assert!(!playing.delay_resume(), "the film doesn't play: nothing waits for it");
        assert!(playing.stopped(&film()).is_none(), "and its silence starts no timer");
    }

    #[test]
    fn it_is_a_new_sound_if_something_else_started_meanwhile() {
        let mut playing = film_gone_quiet(Duration::from_secs(5));
        playing.another_sound();
        assert!(playing.started(&film(), APP).is_some());
        assert!(playing.delay_resume(), "now the music waits for it");
    }

    #[test]
    fn only_a_long_sound_may_have_a_next_episode() {
        let lasted = |app: &str, time| {
            let mut playing = PlayingApps::default();
            playing.started(&call(), APP);
            let source = (app.to_string(), Activity::Sound);
            playing.started(&source, APP);
            playing.now.get_mut(&source).unwrap().since = Instant::now().checked_sub(time).unwrap();
            playing.stopped(&source)
        };
        assert_eq!(lasted("film", Duration::from_secs(10)), Some(true));
        assert_eq!(lasted("film", Duration::from_secs(10 * 60)), Some(false));
        assert_eq!(lasted("call", Duration::from_secs(10 * 60)), Some(true), "the camera of a call");
    }

    /// You are in a call and play music over it. Another call rings, and maybe pauses it.
    fn rings_in_a_call(paused_before: Duration) -> AppState {
        let mut state = state_after(None);
        state.playing.started(&call(), APP);
        let another = ("another call".to_string(), Activity::Call);
        let already = state.playing.started(&another, APP).unwrap();
        state.ring = Some(SystemTime::now() - Duration::from_secs(5));
        state.paused = Some(Held::Music(P));
        state.paused_at = SystemTime::now() - paused_before;
        state.playing.paused_next_to(already);
        assert!(state.playing.stopped(&another).is_some(), "you declined it");
        assert!(!state.playing.delay_resume() && state.playing.in_call());
        state
    }

    #[test]
    fn during_a_call_what_another_one_paused_while_it_rang_comes_back() {
        let mut state = rings_in_a_call(Duration::from_secs(4));
        assert!(state.keep_what_a_ring_paused().is_some());
        assert!(state.paused == Some(Held::Music(P)));
    }

    #[test]
    fn during_a_call_nothing_else_comes_back() {
        let mut older = rings_in_a_call(Duration::from_secs(60));
        older.keep_what_a_ring_paused();
        assert!(older.paused.is_none(), "it was paused before the ring");
        let mut answered = rings_in_a_call(Duration::from_secs(4));
        answered.ring = None;
        assert!(answered.keep_what_a_ring_paused().is_none() && answered.paused.is_none());
    }

    #[test]
    fn what_you_play_while_a_call_rings_waits_for_the_end_of_the_call() {
        let mut playing = PlayingApps::default();
        let before = playing.started(&call(), APP).unwrap(); // it rings and pauses the music
        playing.paused_next_to(before);
        // You answer, and that pauses the video you played meanwhile
        assert!(playing.started(&call(), APP).unwrap().is_empty(), "the call itself wasn't there before");
        playing.paused_next_to(playing.before_video_held());
        assert!(playing.delay_resume());
        assert!(playing.stopped(&call()).is_some());
        assert!(!playing.delay_resume());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn what_we_paused_is_known_by_its_app() {
        let film = crate::films::find("com.apple.TV").unwrap();
        assert_eq!(Held::Film(film).id(), "com.apple.TV");
        assert_eq!(Held::Music(Player::Spotify).id(), "com.spotify.client");
        assert_ne!(Held::Film(film), Held::Film(crate::films::find("com.apple.QuickTimePlayerX").unwrap()));
    }

    #[test]
    fn without_a_command_it_was_you() {
        assert!(!state_after(None).was_us(P, true, Instant::now()));
        assert!(!state_after(None).was_us(P, false, Instant::now()));
    }

    #[test]
    fn our_pause_counts_once_then_it_is_you() {
        let mut state = state_after(Some(Command::Paused(Instant::now())));
        assert!(state.was_us(P, false, Instant::now()));
        assert!(!state.was_us(P, true, Instant::now()));
    }

    #[test]
    fn our_resume_counts_once_then_it_is_you() {
        let mut state = state_after(Some(Command::Resumed(Instant::now())));
        assert!(state.was_us(P, true, Instant::now()));
        assert!(!state.was_us(P, false, Instant::now()));
    }

    #[test]
    fn an_answer_older_than_our_pause_is_not_you() {
        let asked_at = Instant::now();
        let mut state = state_after(Some(Command::Paused(Instant::now())));
        assert!(state.was_us(P, true, asked_at)); // it was playing just before we paused it
        assert!(state.was_us(P, false, Instant::now())); // and now our pause is seen
    }

    #[test]
    fn you_press_play_after_our_pause() {
        let mut state = state_after(Some(Command::Paused(Instant::now())));
        assert!(!state.was_us(P, true, Instant::now() + Duration::from_millis(1)));
    }
}

