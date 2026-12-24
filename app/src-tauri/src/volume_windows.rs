// Volume per app on Windows. Windows keeps a volume for each app itself, in its volume mixer: we only
// move that one, so the two always show the same, and it stays when AudioFocus closes.
// One thread asks Windows and tells it: the windows of AudioFocus read what it saw last and never wait.
use crate::apps::same_app;
use crate::audio_sessions::{self, NO_SOUND, text};
use crate::programs::{self, App};
use crate::state::Hub;
use crate::volume_rules::{Decision, Heard, Silence, decide, fading, same, seen, to_bring_back, trusts_windows, unmutes};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl2, ISimpleAudioVolume, eRender,
};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::Interface;

/// The row of the volume lists that is always there: an ID in place of a program, and its name
pub const SYSTEM: &str = "system-sounds";
pub const SYSTEM_NAME: &str = "System sounds";

/// One app in the volume lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    pub id: String,
    pub name: String,
    /// 0...1; 0 also if you muted it in the mixer of Windows
    pub volume: f32,
    pub playing: bool,
}

/// What the thread saw last: the system's own sounds first, then the apps that played since AudioFocus
/// opened and those that aren't at 100%.
static LEVELS: Mutex<Vec<Level>> = Mutex::new(Vec::new());

enum Ask {
    /// You moved the slider of an app
    Volume(String, f32),
    /// Bring this app down to silence before its music resumes. Answers whether it did.
    Silence(String, Sender<bool>),
    /// Its music resumed, or didn't (false): back up to your volume
    Rise(bool),
    /// AudioFocus closes: your volume at once
    Close(Sender<()>),
}

static ASKS: OnceLock<Sender<Ask>> = OnceLock::new();

pub fn levels() -> Vec<Level> {
    let mut levels = LEVELS.lock().unwrap().clone();
    if !levels.iter().any(|level| level.id == SYSTEM) {
        levels.insert(0, Level { id: SYSTEM.into(), name: SYSTEM_NAME.into(), volume: 1.0, playing: true });
    }
    levels
}

pub fn is_full(volume: f32) -> bool {
    volume >= 0.995
}

pub fn set(id: &str, volume: f32) {
    let volume = volume.clamp(0.0, 1.0);
    // At once in the lists, or the slider would go back for a moment
    if let Some(level) = LEVELS.lock().unwrap().iter_mut().find(|level| level.id == id) {
        level.volume = volume;
    }
    if let Some(asks) = ASKS.get() {
        let _ = asks.send(Ask::Volume(id.to_string(), volume));
    }
}

/// An answer comes in a few ms: Windows is only slow when an output goes away.
const ANSWER_WITHIN: Duration = Duration::from_secs(1);

/// Plays the music of an app again, from silence up to your volume. Returns as soon as it plays: the volume goes up
/// on its own. False if the fade can't start: `play` wasn't called.
pub fn fade_in(id: &str, play: impl FnOnce() -> bool) -> bool {
    let Some(asks) = ASKS.get() else { return false };
    let (tx, silent) = channel();
    let _ = asks.send(Ask::Silence(id.to_string(), tx));
    if !silent.recv_timeout(ANSWER_WITHIN).unwrap_or(false) {
        let _ = asks.send(Ask::Rise(false)); // if it answers late, it goes back up
        return false;
    }
    let plays = play();
    let _ = asks.send(Ask::Rise(plays));
    true
}

/// Closing during a fade: Windows would keep the low volume of that moment.
pub fn before_closing() {
    let Some(asks) = ASKS.get() else { return };
    let (tx, done) = channel();
    let _ = asks.send(Ask::Close(tx));
    let _ = done.recv_timeout(ANSWER_WITHIN);
}

/// The apps without sound now, and for how long.
static SILENCES: Mutex<Option<HashMap<String, Silence>>> = Mutex::new(None);

/// How long this app has been playing without any sound, in seconds: muted, or silent. 0 if we can't tell.
pub fn silence(id: &str) -> f64 {
    let silences = SILENCES.lock().unwrap();
    let of_app = silences.iter().flatten().filter(|(program, _)| same_app(id, program));
    // The launcher of a game may be silent while the game plays
    of_app.map(|(_, silence)| silence.lasts(Instant::now()).as_secs_f64()).reduce(f64::min).unwrap_or(0.0)
}

/// How often we listen, while an app plays.
const LISTEN_EVERY: Duration = Duration::from_millis(100);

/// How often we look for new apps, new outputs and what you did in the mixer.
const LOOK_EVERY: Duration = Duration::from_secs(1);

pub fn start(hub: Hub) {
    let (tx, rx) = channel::<Ask>();
    let _ = ASKS.set(tx);
    std::thread::spawn(move || {
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            return log!("volumes: Windows doesn't let us start: {e}");
        }
        let mut mixer = Mixer { hub, sessions: Vec::new(), known: HashMap::new(), waiting: HashSet::new(), listed: HashSet::new(), measured: HashSet::new(), error: String::new(), fade: None, cut_short: read_cut_short() };
        mixer.look(true);
        let mut looked = Instant::now();
        loop {
            let next_look = LOOK_EVERY.saturating_sub(looked.elapsed());
            let wait = if mixer.app_plays() { next_look.min(LISTEN_EVERY) } else { next_look };
            match rx.recv_timeout(if mixer.fade.is_some() { wait.min(FADE_STEP) } else { wait }) {
                Ok(first) => {
                    // While you drag there are many: only the last volume of each app matters
                    let mut last = HashMap::new();
                    for ask in std::iter::once(first).chain(rx.try_iter()) {
                        match ask {
                            Ask::Volume(id, volume) => _ = last.insert(id, volume),
                            Ask::Silence(id, answer) => _ = answer.send(mixer.silence(&id)),
                            Ask::Rise(true) => mixer.rise(),
                            Ask::Rise(false) => mixer.end_fade(),
                            Ask::Close(done) => {
                                mixer.end_fade();
                                let _ = done.send(());
                            }
                        }
                    }
                    if !last.is_empty() {
                        for (id, volume) in last {
                            mixer.set(&id, volume);
                        }
                        mixer.publish();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            mixer.fade_step();
            if looked.elapsed() >= LOOK_EVERY {
                mixer.look(false);
                looked = Instant::now();
            }
            mixer.listen();
        }
    });
}

/// The sound of one program on one output. An app can have several.
struct Session {
    /// Its name for Windows, different each time the app opens
    key: String,
    /// None: the system's own sounds
    app: Option<App>,
    /// The ID of its output
    output: String,
    control: IAudioSessionControl2,
    level: ISimpleAudioVolume,
    meter: IAudioMeterInformation,
    volume: f32,
    muted: bool,
    playing: bool,
}

impl Session {
    fn id(&self) -> &str {
        self.app.as_ref().map_or(SYSTEM, |app| &app.id)
    }

    /// `you_moved_it`: its slider, not us bringing your volume back.
    fn set(&mut self, volume: f32, you_moved_it: bool) -> windows::core::Result<()> {
        unsafe {
            self.level.SetMasterVolume(volume, std::ptr::null())?;
            if unmutes(self.muted, volume, you_moved_it) {
                self.level.SetMute(false, std::ptr::null())?;
                self.muted = false;
            }
        }
        self.volume = volume;
        Ok(())
    }
}

struct Mixer {
    hub: Hub,
    sessions: Vec<Session>,
    /// By session: its app and the volume it had. None: a program we can't tell the app of
    known: HashMap<String, (Option<App>, f32)>,
    /// The apps whose slider you moved while they weren't open: when one opens it gets that volume
    waiting: HashSet<String>,
    /// The apps in the lists: once there, they stay until AudioFocus closes
    listed: HashSet<String>,
    /// The apps whose sound at 0% is in the log
    measured: HashSet<String>,
    /// The last one written in the log
    error: String,
    fade: Option<Fade>,
    /// A fade that didn't get to its end, because the app or AudioFocus closed: the app and your volume, to put back
    /// when it opens again
    cut_short: Option<(String, f32)>,
}

/// "Fade in when music resumes". Meanwhile the low volume is only between us and Windows: the sessions, the sliders
/// and the settings go on with yours.
struct Fade {
    id: String,
    /// Your volume
    full: f32,
    /// What we gave Windows last
    now: f32,
    /// When its music resumed. None: not yet
    since: Option<Instant>,
    /// The sessions that have `now`: the app may open another one when its music resumes
    given: HashSet<String>,
}

const FADE_STEP: Duration = Duration::from_millis(50);

/// Windows keeps the volume of an app also while it's closed: until the fade is over, yours is written here too.
fn cut_short_file() -> std::path::PathBuf {
    crate::settings::settings_path().join("fade-in.json")
}

fn read_cut_short() -> Option<(String, f32)> {
    serde_json::from_str(&std::fs::read_to_string(cut_short_file()).ok()?).ok()
}

impl Mixer {
    /// Asks Windows for everything again.
    fn look(&mut self, at_start: bool) {
        let mut sessions = match self.ask() {
            Ok(sessions) => sessions,
            Err(e) => {
                let e = e.to_string();
                if e != self.error {
                    log!("volumes: {e}");
                    self.error = e;
                }
                Vec::new() // no output at all, for example
            }
        };
        let saved = self.hub.state.lock().unwrap().volumes.clone();
        let mut known = HashMap::new();
        let mut decided = HashSet::new(); // at start, one session speaks for its app: the first that plays
        sessions.sort_by_key(|session| !session.playing);
        // Those first: they may say that you used the mixer, and the other outputs get that volume
        let trusts = |session: &Session| trusts_windows(at_start, saved.iter().find(|v| v.id == session.id()), &session.output);
        if let Some(fade) = &self.fade {
            for session in sessions.iter_mut().filter(|session| session.id() == fade.id) {
                session.volume = fade.full;
            }
        }
        self.bring_back(&mut sessions);
        let mut order: Vec<(bool, usize)> = sessions.iter().enumerate().map(|(i, session)| (trusts(session), i)).collect();
        order.sort_by_key(|(trusted, _)| !trusted);
        for (trusted, i) in order {
            let session = &mut sessions[i];
            let Some(app) = session.app.clone() else { continue };
            if session.playing || session.muted || !same(session.volume, 1.0) {
                self.listed.insert(app.id.clone());
            }
            let before = self.known.get(&session.key).map(|(_, volume)| *volume);
            // Not from `saved`: a session before this one may have changed it
            let wanted = self.hub.state.lock().unwrap().volumes.iter().find(|v| v.id == app.id).map(|v| v.volume);
            if before.is_none() {
                log!("volume {}: \"{}\", at {}%{}", app.id, app.name, percent(session.volume), if session.muted { ", muted" } else { "" });
            }
            if !trusted || decided.insert(app.id.clone()) {
                let you_moved_it = self.waiting.contains(&app.id);
                let decision = match (decide(trusted, before, session.volume, wanted), wanted) {
                    // The volume is right already, but you want to hear it
                    (Decision::Nothing, Some(wanted)) if unmutes(session.muted, wanted, you_moved_it) => Decision::Set(wanted),
                    (decision, _) => decision,
                };
                match decision {
                    Decision::Nothing => {}
                    Decision::Set(volume) => match session.set(volume, you_moved_it) {
                        Ok(()) => log!("volume {}: back to your {}%", app.id, percent(volume)),
                        Err(e) => log!("volume {}: Windows didn't take {}%: {e}", app.id, percent(volume)),
                    },
                    Decision::Remember(volume) => {
                        log!("volume {}: {}% in the mixer of Windows", app.id, percent(volume));
                        crate::ui::remember_volume(&self.hub, &app.id, &app.name, volume, true);
                    }
                }
            }
            known.insert(session.key.clone(), (Some(app), session.volume));
        }
        for app in sessions.iter().filter_map(|session| session.app.as_ref()) {
            self.waiting.remove(&app.id);
        }
        {
            let mut s = self.hub.state.lock().unwrap();
            let mut new = false;
            for session in &sessions {
                new |= seen(&mut s.volumes, session.id(), &session.output, session.volume);
            }
            if new {
                crate::settings::save_state(&s);
            }
        }
        // Those we can't tell the app of: not to ask again every second
        known.extend(self.known.drain().filter(|(_, (app, _))| app.is_none()));
        self.known = known;
        self.sessions = sessions;
        self.publish();
    }

    /// After a fade that didn't get to its end.
    fn bring_back(&mut self, sessions: &mut [Session]) {
        let Some((app, full)) = &self.cut_short else { return };
        let Some(low) = to_bring_back(sessions.iter().map(|session| (session.id(), session.volume)), app, *full) else { return };
        for i in low {
            if sessions[i].set(*full, false).is_ok() {
                log!("volume {app}: back to {}%, a fade in had stopped halfway", percent(*full));
            }
        }
        self.cut_short = None;
        let _ = std::fs::remove_file(cut_short_file());
    }

    /// Every session on every output in use, the default one first.
    fn ask(&mut self) -> windows::core::Result<Vec<Session>> {
        let mut unknown = HashSet::new();
        let mut sessions = Vec::new();
        for (output, control) in audio_sessions::all(eRender)? {
            if let Some(session) = self.read(control, &output, &mut unknown) {
                sessions.push(session);
            }
        }
        // Closed since then
        self.known.retain(|key, (app, _)| app.is_some() || unknown.contains(key));
        Ok(sessions)
    }

    fn read(&mut self, control: IAudioSessionControl2, output: &str, unknown: &mut HashSet<String>) -> Option<Session> {
        unsafe {
            let state = control.GetState().ok()?;
            if state == AudioSessionStateExpired {
                return None;
            }
            let key = text(control.GetSessionInstanceIdentifier().ok()?);
            let app = if control.IsSystemSoundsSession() == S_OK {
                None
            } else {
                let app = match self.known.get(&key) {
                    Some((app, _)) => app.clone(),
                    None => control.GetProcessId().ok().and_then(programs::app_of),
                };
                if app.is_none() {
                    unknown.insert(key.clone());
                    self.known.insert(key, (None, 1.0));
                    return None;
                }
                app
            };
            let level: ISimpleAudioVolume = control.cast().ok()?;
            let meter: IAudioMeterInformation = control.cast().ok()?;
            let volume = level.GetMasterVolume().ok()?;
            let muted = level.GetMute().is_ok_and(|muted| muted.as_bool());
            Some(Session { key, app, output: output.into(), volume, muted, playing: state == AudioSessionStateActive, control, level, meter })
        }
    }

    fn app_plays(&self) -> bool {
        self.sessions.iter().any(|session| session.playing && session.app.is_some())
    }

    /// Which apps are muted. An app with several sounds is only if none of them is heard.
    fn listen(&mut self) {
        let mut heard: HashMap<&str, Heard> = HashMap::new();
        for session in self.sessions.iter().filter(|session| session.playing) {
            let Some(app) = &session.app else { continue };
            let Ok(sound) = (unsafe { session.meter.GetPeakValue() }) else { continue };
            let now = if session.muted {
                Heard::MutedInMixer
            } else if session.volume == 0.0 {
                if self.measured.insert(app.id.clone()) {
                    log!("{}: at 0% Windows hears {sound:e} of it", app.id);
                }
                Heard::CantTell
            } else if sound > NO_SOUND {
                Heard::Sound
            } else {
                Heard::Zeros
            };
            // The first of these that is true of one of its sounds
            let order = [Heard::Sound, Heard::CantTell, Heard::Zeros, Heard::MutedInMixer];
            let rank = |heard: Heard| order.iter().position(|&h| h == heard);
            let of_app = heard.entry(&app.id).or_insert(now);
            if rank(now) < rank(*of_app) {
                *of_app = now;
            }
        }
        let mut silences = SILENCES.lock().unwrap();
        let silences = silences.get_or_insert_default();
        silences.retain(|id, _| heard.contains_key(id.as_str())); // not playing any more
        for (id, heard) in heard {
            if let Some(change) = silences.entry(id.to_string()).or_default().hear(heard, Instant::now()) {
                log!("{id}: {change}");
            }
        }
    }

    /// For a fade in. False if there is nothing to hear: the app isn't open, or you muted it.
    fn silence(&mut self, id: &str) -> bool {
        let of_app = |session: &&Session| session.id() == id;
        let Some(full) = self.sessions.iter().find(of_app).map(|session| session.volume) else { return false };
        if self.fade.is_some() || same(full, 0.0) || self.sessions.iter().filter(of_app).any(|session| session.muted) {
            return false;
        }
        let written = serde_json::to_string(&(id, full)).map_err(std::io::Error::from).and_then(|text| std::fs::write(cut_short_file(), text));
        if let Err(e) = written {
            log!("{id}: no fade in, its volume can't be kept safe: {e}");
            return false;
        }
        self.fade = Some(Fade { id: id.into(), full, now: 0.0, since: None, given: HashSet::new() });
        let there = self.fade_to(0.0);
        if !there {
            self.forget_fade();
        }
        there
    }

    fn rise(&mut self) {
        if let Some(fade) = &mut self.fade {
            fade.since = Some(Instant::now());
        }
    }

    fn fade_step(&mut self) {
        let Some(fade) = &self.fade else { return };
        let Some(since) = fade.since else { return };
        let (full, since) = (fade.full, since.elapsed());
        let given = self.sessions.iter().filter(|session| fade.given.contains(&session.key));
        let moved = given.filter_map(|session| unsafe { session.level.GetMasterVolume() }.ok()).find(|volume| !same(*volume, fade.now));
        if let Some(moved) = moved {
            log!("volume {}: {}% in the mixer of Windows during the fade in", fade.id, percent(moved));
            self.fade_to(moved); // the next look finds it, and remembers it
            return self.forget_fade();
        }
        match fading(full, since) {
            Some(volume) => _ = self.fade_to(volume),
            None => self.end_fade(),
        }
    }

    /// True if the app is still there.
    fn fade_to(&mut self, volume: f32) -> bool {
        let Some(fade) = &mut self.fade else { return false };
        fade.now = volume;
        fade.given.clear();
        for session in self.sessions.iter().filter(|session| session.id() == fade.id) {
            // Of an app that closed, Windows may still take the volume
            let there = unsafe { session.control.GetState() }.is_ok_and(|state| state != AudioSessionStateExpired);
            if there && unsafe { session.level.SetMasterVolume(volume, std::ptr::null()) }.is_ok() {
                fade.given.insert(session.key.clone());
            }
        }
        !fade.given.is_empty()
    }

    fn forget_fade(&mut self) {
        self.fade = None;
        let _ = std::fs::remove_file(cut_short_file());
    }

    /// Your volume again, whatever point it was at.
    fn end_fade(&mut self) {
        let Some(full) = self.fade.as_ref().map(|fade| fade.full) else { return };
        if self.fade_to(full) {
            log!("volume {}%: the fade in is over", percent(full));
            self.forget_fade();
        } else if let Some(fade) = self.fade.take() {
            log!("volume {}: it closed during the fade in", fade.id);
            self.cut_short = Some((fade.id, full));
        }
    }

    fn set(&mut self, id: &str, volume: f32) {
        // You moved its slider: from now on it's this one
        if self.fade.as_ref().is_some_and(|fade| fade.id == id) {
            self.forget_fade();
        }
        let mut found = false;
        for session in self.sessions.iter_mut().filter(|session| session.id() == id) {
            found = true;
            if let Err(e) = session.set(volume, true) {
                log!("volume {id}: Windows didn't take {}%: {e}", percent(volume));
                continue;
            }
            if let Some((_, known)) = self.known.get_mut(&session.key) {
                *known = volume; // it was us, not the mixer
            }
        }
        if found {
            self.waiting.remove(id);
        } else {
            self.waiting.insert(id.to_string());
        }
    }

    fn publish(&self) {
        let mut levels: Vec<Level> = Vec::new();
        for session in &self.sessions {
            let id = session.id();
            let system = session.app.is_none();
            if let Some(level) = levels.iter_mut().find(|level| level.id == id) {
                level.playing |= session.playing;
                continue; // the first is the one that plays, or the one on the default output
            }
            if !system && !self.listed.contains(id) {
                continue;
            }
            levels.push(Level {
                id: id.to_string(),
                name: session.app.as_ref().map_or(SYSTEM_NAME, |app| &app.name).to_string(),
                volume: if session.muted { 0.0 } else { session.volume },
                playing: system || session.playing,
            });
        }
        levels.sort_by_key(|level| (level.id != SYSTEM, level.name.to_lowercase()));
        *LEVELS.lock().unwrap() = levels;
    }
}

fn percent(volume: f32) -> f32 {
    (volume * 100.0).round()
}
