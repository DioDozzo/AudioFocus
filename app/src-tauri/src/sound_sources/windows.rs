// The listed apps whose sound pauses the rest. The volume mixer of Windows tells which programs send sound
// or use the microphone (measured in guide 03).
use super::{Ask, Heard, Known, OpenGame, Program, Sent, Stretch, Unheard, changes, film_sounds, films_apart, films_now, heard_now, log_unheard, start_again};
use crate::apps::{game, same_app};
use crate::audio_sessions::{self, NO_SOUND};
use crate::media;
use crate::programs::{self, App};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, IAudioSessionControl2, ISimpleAudioVolume, eCapture, eRender,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::Interface;

/// The listed apps, from the settings: (name of the program, only its videos and calls).
static SOURCES: RwLock<Vec<(String, bool)>> = RwLock::new(Vec::new());

/// "On video mute → resume music", which counts for apps too.
static MUTE_COUNTS: AtomicBool = AtomicBool::new(true);

/// `_ring_counts`: only for macOS. Windows doesn't tell a call that rings from any other long sound.
pub fn configure(sources: Vec<(String, bool)>, mute_counts: bool, _ring_counts: bool) {
    *SOURCES.write().unwrap() = sources;
    MUTE_COUNTS.store(mute_counts, Ordering::SeqCst);
}

/// What the ears heard last, listed or not: the settings window reads it and never waits.
static NOW: Mutex<Vec<Playing>> = Mutex::new(Vec::new());

struct Playing {
    app: App,
    /// None: it's too soon to tell
    video_or_call: Option<bool>,
}

/// True for a video or a call, as opposed to any other sound. What an app is in the list is decided when you
/// add it, so the ones it's too soon to tell about aren't here yet.
pub fn programs_using_audio() -> Vec<(String, bool)> {
    NOW.lock().unwrap().iter().filter_map(|playing| Some((playing.app.id.clone(), playing.video_or_call?))).collect()
}

/// A listed app sends a sound that may become a video: nothing should come back over it.
static TOO_SOON: AtomicBool = AtomicBool::new(false);

pub fn too_soon_to_tell() -> bool {
    TOO_SOON.load(Ordering::SeqCst)
}

/// The games that have played and are still open, by their first program in the list of the games.
static OPEN_GAMES: LazyLock<Mutex<HashMap<&'static str, OpenGame>>> = LazyLock::new(Default::default);

fn game_pid(programs: &'static [&'static str]) -> Option<u32> {
    let mut games = OPEN_GAMES.lock().unwrap();
    let open = OpenGame::look(games.remove(programs[0]), programs::open(programs))?;
    let pid = open.pid;
    games.insert(programs[0], open);
    Some(pid)
}

/// The process of an app that plays now: a different one means it was closed and opened again.
pub fn app_pid(app: &str) -> Option<i32> {
    if let Some(game) = game(app) {
        return game_pid(game.windows).map(|pid| pid as i32);
    }
    NOW.lock().unwrap().iter().find(|playing| same_app(app, &playing.app.id)).map(|playing| playing.app.pid as i32)
}

const EVERY: Duration = Duration::from_millis(100);

/// How often we look for new sounds: asking for the list takes longer than reading it.
const LOOK_EVERY: Duration = Duration::from_millis(500);

pub fn start(tx: Sender<Heard>) {
    std::thread::spawn(move || {
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            return log!("the other apps: Windows doesn't let us listen: {e}");
        }
        let mut ears = Ears::default();
        let mut before = BTreeSet::new();
        let mut known = Known::default();
        let mut sounding = HashSet::new();
        let mut unheard = Unheard::new();
        let mut unheard_before = HashMap::new();
        let mut sent = Sent::new();
        let mut with_player = BTreeSet::new();
        loop {
            let programs = ears.programs();
            let sources = SOURCES.read().unwrap().clone();
            let (films, sources) = films_apart(sources, &|app| crate::films::find(app).is_some(), &media::is_open);
            let open = ears.sessions.iter().map(|session| (session.app.pid, session.app.id.as_str()));
            start_again(&mut with_player, &films, open, &mut ears.heard, Instant::now());
            let mute_counts = MUTE_COUNTS.load(Ordering::SeqCst);
            let ask = Ask {
                silence: &|app| Some(if mute_counts { crate::volume::silence(app) } else { 0.0 }),
                plays: &|_| None,
                // The voices of a call are long sounds too
                shows: &|process, in_call| !in_call && ears.plays_a_video(process),
                why_not: &|_| "too short to be a video".into(),
            };
            let active = heard_now(&programs, &sources, &mut known, &mut sounding, &mut unheard, &ask);
            let films: Vec<_> = films
                .into_iter()
                .filter(|(app, _)| {
                    let plays = media::plays_now(app) == Some(media::Kind::Video);
                    film_sounds(app, plays, plays && ears.sends(app), &mut sent, Instant::now())
                })
                .collect();
            let active = &active | &films_now(&films, &|_| true, ask.silence, &mut sounding);
            log_unheard(&unheard, &mut unheard_before);
            let too_soon = programs.iter().any(|program| {
                let listed = sources.iter().any(|(app, videos_and_calls)| *videos_and_calls && same_app(app, &program.id));
                listed && !known.calls.contains(&program.key) && ears.is_too_short_to_tell(program.key)
            });
            TOO_SOON.store(too_soon, Ordering::SeqCst);
            ears.publish(&programs);
            for heard in changes(&before, &active, &sounding) {
                if tx.send(heard).is_err() {
                    return;
                }
            }
            before = active;
            std::thread::sleep(EVERY);
        }
    });
}

/// The sound of one program on one output, or its microphone.
struct Session {
    app: App,
    microphone: bool,
    control: IAudioSessionControl2,
    meter: IAudioMeterInformation,
    volume: ISimpleAudioVolume,
}

#[derive(Default)]
struct Ears {
    sessions: Vec<Session>,
    looked: Option<Instant>,
    /// The app of each session, by its name for Windows. None if Windows doesn't tell
    apps: HashMap<String, Option<App>>,
    /// The sound of each app we have heard, by process: a session is open also before its first sound
    heard: HashMap<u32, Stretch>,
    /// The last one written in the log
    error: String,
}

impl Ears {
    fn look(&mut self) {
        let mut open = HashSet::new();
        let mut sessions = Vec::new();
        for (microphone, flow) in [(false, eRender), (true, eCapture)] {
            match audio_sessions::all(flow) {
                Ok(all) => sessions.extend(all.into_iter().filter_map(|(_, control)| self.read(control, microphone, &mut open))),
                Err(e) => {
                    let e = e.to_string();
                    if e != self.error {
                        log!("the other apps: {e}");
                        self.error = e;
                    }
                }
            }
        }
        self.apps.retain(|key, _| open.contains(key));
        // The launcher may close during the match: we must have seen the two together
        let games: Vec<_> = OPEN_GAMES.lock().unwrap().keys().copied().collect();
        for name in games {
            game(name).map(|game| game_pid(game.windows));
        }
        self.sessions = sessions;
    }

    fn read(&mut self, control: IAudioSessionControl2, microphone: bool, open: &mut HashSet<String>) -> Option<Session> {
        unsafe {
            if control.IsSystemSoundsSession() == S_OK || control.GetState().ok()? == AudioSessionStateExpired {
                return None;
            }
            let key = audio_sessions::text(control.GetSessionInstanceIdentifier().ok()?);
            open.insert(key.clone());
            let app = self.apps.entry(key).or_insert_with(|| control.GetProcessId().ok().and_then(programs::app_of)).clone()?;
            Some(Session { app, microphone, meter: control.cast().ok()?, volume: control.cast().ok()?, control })
        }
    }

    /// The programs that send sound or use the microphone now, one for each open app.
    fn programs(&mut self) -> Vec<Program> {
        if self.looked.is_none_or(|at| at.elapsed() >= LOOK_EVERY) {
            self.look();
            self.looked = Some(Instant::now());
        }
        let now = Instant::now();
        let mut programs: Vec<Program> = Vec::new();
        let mut sending = HashSet::new();
        for Session { app, microphone, control, meter, volume } in &self.sessions {
            if !unsafe { control.GetState() }.is_ok_and(|state| state == AudioSessionStateActive) {
                continue;
            }
            let i = programs.iter().position(|program| program.key == app.pid).unwrap_or_else(|| {
                programs.push(Program { key: app.pid, id: app.id.clone(), sound: false, microphone: false });
                programs.len() - 1
            });
            if *microphone {
                programs[i].microphone = true;
                continue;
            }
            sending.insert(app.pid);
            // A session is "active" also without a sound, and for 10 s after it: only a sound you hear starts one
            let muted = unsafe { volume.GetMute() }.is_ok_and(|muted| muted.as_bool());
            if !muted && unsafe { meter.GetPeakValue() }.is_ok_and(|peak| peak > NO_SOUND) {
                self.heard.entry(app.pid).or_insert_with(|| Stretch::new(now)).hears(now);
            }
            programs[i].sound |= self.heard.contains_key(&app.pid);
        }
        // Not at once: with new headphones Windows closes the sound of an app and opens it again
        self.heard.retain(|process, stretch| sending.contains(process) || !stretch.is_over(now));
        programs.retain(|program| program.sound || program.microphone);
        programs
    }

    /// It has a sound open in Windows now, also a silent one.
    fn sends(&self, app: &str) -> bool {
        let mut of_app = self.sessions.iter().filter(|session| !session.microphone && same_app(app, &session.app.id));
        of_app.any(|session| unsafe { session.control.GetState() }.is_ok_and(|state| state == AudioSessionStateActive))
    }

    fn publish(&self, programs: &[Program]) {
        *NOW.lock().unwrap() = programs
            .iter()
            .filter_map(|program| {
                let app = self.sessions.iter().find(|session| session.app.pid == program.key)?.app.clone();
                let video_or_call = if program.microphone {
                    Some(true)
                } else {
                    self.heard.get(&program.key)?.plays_videos(Instant::now())
                };
                Some(Playing { app, video_or_call })
            })
            .collect();
    }

    fn plays_a_video(&self, process: u32) -> bool {
        self.heard.get(&process).is_some_and(|stretch| stretch.is_video(Instant::now()))
    }

    fn is_too_short_to_tell(&self, process: u32) -> bool {
        self.heard.get(&process).is_some_and(|stretch| stretch.is_too_short_to_tell(Instant::now()))
    }
}
