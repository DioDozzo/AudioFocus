// The listed apps whose sound pauses the rest. Core Audio tells which programs send sound or use the
// microphone (macOS 14.2+).
use std::ffi::{c_char, c_void, CStr, CString};
use super::{Ask, Heard, Known, Program, Ringing, Shown, Unheard, answers, can_ring, changes, heard_now, log_unheard};
use crate::apps::same_app;
use crate::state::{Activity, Source};
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// The listed apps, from the settings: (bundle ID, only its videos and calls).
static SOURCES: RwLock<Vec<(String, bool)>> = RwLock::new(Vec::new());

/// "On video mute → resume music", which counts for apps too. False also with AudioFocus off: then
/// we don't listen to any app.
static MUTE_COUNTS: AtomicBool = AtomicBool::new(true);

/// "On incoming call → pause music".
static RING_COUNTS: AtomicBool = AtomicBool::new(true);

pub fn configure(sources: Vec<(String, bool)>, mute_counts: bool, ring_counts: bool) {
    RING_COUNTS.store(ring_counts, Ordering::SeqCst);
    *SOURCES.write().unwrap() = sources;
    MUTE_COUNTS.store(mute_counts, Ordering::SeqCst);
}

/// The bundle ID of every program connected to the audio system, playing or not.
pub fn programs_connected() -> Vec<String> {
    processes().into_iter().filter_map(bundle_id).collect()
}

/// Only what plays sound or uses the microphone now: Siri and Control Center are always connected.
/// True for a video or a call, as opposed to any other sound.
pub fn programs_using_audio() -> Vec<(String, bool)> {
    let awake = apps_keeping_screen_awake();
    processes()
        .into_iter()
        .filter(|&p| is_sending_sound(p) || is_using_microphone(p))
        .filter_map(|p| {
            let video = || app_path(p).is_some_and(|path| awake.contains(&path));
            Some((bundle_id(p)?, is_using_microphone(p) || video()))
        })
        .collect()
}

/// The music apps that sent sound the last time we looked, and their helpers.
static MUSIC: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// A music app sends sound now, as the ears heard it. After a pause it goes on for 2 s.
pub fn sends_sound(app: &str) -> bool {
    MUSIC.read().unwrap().iter().any(|program| same_app(app, program))
}

/// The screen tells at once: see `windows.rs`.
pub fn too_soon_to_tell() -> bool {
    false
}

/// The pid of an open app: a different one means it was closed and opened again.
pub fn app_pid(app: &str) -> Option<i32> {
    let id = CString::new(app).ok()?;
    let pid = unsafe { af_app_pid(id.as_ptr()) };
    (pid > 0).then_some(pid)
}

/// The program of macOS that plays the notifications and the ringtones of the apps.
const SYSTEM_SOUNDS: &str = "systemsoundserverd";

/// What is worth asking about a program, its sound and its microphone: both for a listed app, only the sound for a music
/// app and for the one of the ringtones. About 30 programs are connected to the audio system, and each question makes
/// macOS work too: ten times a second, for all of them, it drains the battery.
fn worth_asking(program: &str, sources: &[(String, bool)]) -> (bool, bool) {
    let listed = sources.iter().any(|(app, _)| same_app(app, program));
    (listed || program == SYSTEM_SOUNDS || is_music(program), listed)
}

fn is_music(program: &str) -> bool {
    crate::music::PLAYERS.iter().any(|player| same_app(player.bundle_id(), program))
}

/// The bundle ID of each program connected to the audio system: it keeps the same one while it's there.
type Names = HashMap<u32, String>;

/// What you can hear now from the listed apps, and which of them have a call you haven't answered: see `heard_now`
/// and `Ringing`.
fn active_apps(names: &mut Names, known: &mut Known, ringing: &mut Ringing, sounding: &mut HashSet<String>, unheard: &mut Unheard) -> (BTreeSet<Source>, BTreeSet<String>) {
    let sources = SOURCES.read().unwrap().clone();
    let mute_counts = MUTE_COUNTS.load(Ordering::SeqCst);
    let connected = processes();
    names.retain(|process, _| connected.contains(process));
    for &process in &connected {
        // Not remembered if macOS doesn't know it yet: asked again at the next look
        if !names.contains_key(&process)
            && let Some(id) = bundle_id(process)
        {
            names.insert(process, id);
        }
    }
    let programs: Vec<Program> = connected
        .iter()
        .filter_map(|&key| {
            let id = names.get(&key)?;
            let (ask_sound, ask_microphone) = worth_asking(id, &sources);
            let (sound, microphone) = (ask_sound && is_sending_sound(key), ask_microphone && is_using_microphone(key));
            (sound || microphone).then(|| Program { key, id: id.clone(), sound, microphone })
        })
        .collect();
    *MUSIC.write().unwrap() = programs.iter().filter(|program| program.sound && is_music(&program.id)).map(|program| program.id.clone()).collect();
    let screen_awake = OnceCell::new(); // asked only if a program needs it
    let ask = Ask {
        silence: &|app| if mute_counts { crate::volume::silence(app) } else { None },
        plays: &crate::films::says,
        shows: &|process, _| {
            let awake = screen_awake.get_or_init(apps_keeping_screen_awake);
            app_path(process).is_some_and(|path| awake.contains(&path))
        },
        why_not: &|process| no_screen(app_path(process).as_deref(), screen_awake.get_or_init(apps_keeping_screen_awake).len()),
    };
    let mut active = heard_now(&programs, &sources, known, sounding, unheard, &ask);
    // A call that rings is already the call: if you answer, nothing comes back in between
    let system_sound = programs.iter().any(|program| program.id == SYSTEM_SOUNDS && program.sound);
    let can_ring = if RING_COUNTS.load(Ordering::SeqCst) { can_ring(&sources) } else { Vec::new() };
    let mut rings = ringing.look(Instant::now(), system_sound, &can_ring, shown_by);
    rings.retain(|app| active.insert((app.clone(), Activity::Call))); // not the ones you have answered
    (active, rings)
}

/// Takes about 2 ms: asked at every look while macOS plays a sound, otherwise once a second.
fn shown_by(app: &str) -> Shown {
    let Some(pid) = app_pid(app) else { return Shown::default() };
    let mut windows = [0u32; 64];
    let count = unsafe { af_windows_in_front(pid, windows.as_mut_ptr(), windows.len() as i32) };
    let path = program_path(pid).and_then(|program| outer_app(&program).map(String::from));
    let awake = screen_awake_pids().into_iter().filter(|&(pid, _)| {
        program_path(pid).is_some_and(|program| outer_app(&program).is_some() && outer_app(&program) == path.as_deref())
    });
    let age = awake.map(|(_, age)| age).min_by(f64::total_cmp);
    let screen = age.and_then(|age| Instant::now().checked_sub(Duration::try_from_secs_f64(age.max(0.0)).ok()?));
    Shown { screen, in_front: windows[..count as usize].iter().copied().collect() }
}

/// Stop listening to an app that has been silent this long: setting up again takes up to 2 s.
const STOP_LISTENING_AFTER: Duration = Duration::from_secs(10);

/// How often we ask Core Audio: it doesn't notify changes of 'piro' (measured on 24 Nov).
const EVERY: Duration = Duration::from_millis(100);

pub fn start(tx: Sender<Heard>) {
    std::thread::spawn(move || {
        let (mut before, mut rang) = (BTreeSet::new(), BTreeSet::new());
        let (mut names, mut known) = (Names::new(), Known::default());
        let mut ringing = Ringing::default();
        let mut sounding = HashSet::new();
        let mut unheard = Unheard::new();
        let mut unheard_before: HashMap<String, &'static str> = HashMap::new();
        let mut listening: HashMap<String, Instant> = HashMap::new(); // app → last sound
        loop {
            let (active, rings) = active_apps(&mut names, &mut known, &mut ringing, &mut sounding, &mut unheard);
            log_unheard(&unheard, &mut unheard_before);
            let now = Instant::now();
            // Before the audio permission worked, the first tap would ask for it: only lowering a volume may
            let mute_counts = MUTE_COUNTS.load(Ordering::SeqCst) && crate::volume::may_listen();
            for app in sounding.iter().filter(|_| mute_counts) {
                if listening.insert(app.clone(), now).is_none() {
                    crate::volume::listen(app, true);
                }
            }
            listening.retain(|app, last| {
                let keep = mute_counts && now.duration_since(*last) < STOP_LISTENING_AFTER;
                if !keep {
                    crate::volume::listen(app, false);
                }
                keep
            });
            for heard in answers(changes(&before, &active, &sounding), &rang, &rings, &active) {
                if tx.send(heard).is_err() {
                    return;
                }
            }
            (before, rang) = (active, rings);
            std::thread::sleep(EVERY);
        }
    });
}

// --- Core Audio, called directly (no extra crate) ---

#[repr(C)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringGetCString(string: *const c_void, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFRelease(object: *const c_void);
}

const SYSTEM_OBJECT: u32 = 1;
const UTF8: u32 = 0x0800_0100;

/// Core Audio names its properties with four letters, e.g. "prs#".
fn address(selector: &[u8; 4]) -> PropertyAddress {
    PropertyAddress {
        selector: u32::from_be_bytes(*selector),
        scope: u32::from_be_bytes(*b"glob"),
        element: 0,
    }
}

/// Core Audio's own number (not the pid) of every program connected to the audio system.
fn processes() -> Vec<u32> {
    let addr = address(b"prs#");
    let mut size = 0u32;
    unsafe {
        if AudioObjectGetPropertyDataSize(SYSTEM_OBJECT, &addr, 0, std::ptr::null(), &mut size) != 0 {
            return Vec::new();
        }
        let mut ids = vec![0u32; size as usize / 4];
        if AudioObjectGetPropertyData(SYSTEM_OBJECT, &addr, 0, std::ptr::null(), &mut size, ids.as_mut_ptr().cast()) != 0 {
            return Vec::new();
        }
        ids.truncate(size as usize / 4);
        ids
    }
}

fn bundle_id(process: u32) -> Option<String> {
    let addr = address(b"pbid");
    let mut string: *const c_void = std::ptr::null();
    let mut size = std::mem::size_of::<*const c_void>() as u32;
    unsafe {
        if AudioObjectGetPropertyData(process, &addr, 0, std::ptr::null(), &mut size, (&mut string as *mut *const c_void).cast()) != 0
            || string.is_null()
        {
            return None;
        }
        let mut buffer = [0 as c_char; 256];
        let ok = CFStringGetCString(string, buffer.as_mut_ptr(), buffer.len() as isize, UTF8);
        CFRelease(string); // macOS gave us a copy: we must free it
        if ok == 0 {
            return None;
        }
        Some(CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned())
    }
}

fn is_sending_sound(process: u32) -> bool {
    is_on(process, b"piro")
}

fn is_using_microphone(process: u32) -> bool {
    is_on(process, b"piri")
}

fn is_on(process: u32, property: &[u8; 4]) -> bool {
    number(process, property) == Some(1)
}

fn number(process: u32, property: &[u8; 4]) -> Option<u32> {
    let addr = address(property);
    let mut value = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        AudioObjectGetPropertyData(process, &addr, 0, std::ptr::null(), &mut size, (&mut value as *mut u32).cast())
    };
    (status == 0).then_some(value)
}

// --- The programs behind the sounds ---

unsafe extern "C" {
    fn af_screen_awake_pids(pids: *mut i32, ages: *mut f64, max: i32) -> i32;
    fn af_windows_in_front(pid: i32, windows: *mut u32, max: i32) -> i32;
    fn af_app_pid(bundle_id: *const c_char) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

/// Every program that keeps the screen on now, and for how many seconds.
fn screen_awake_pids() -> Vec<(i32, f64)> {
    let (mut pids, mut ages) = ([0i32; 64], [0f64; 64]);
    let count = unsafe { af_screen_awake_pids(pids.as_mut_ptr(), ages.as_mut_ptr(), pids.len() as i32) };
    pids.into_iter().zip(ages).take(count as usize).collect()
}

/// The path of every .app that keeps the screen on now. Not the bundle IDs: in Discord the main
/// program keeps the screen on and a helper plays the sound, but both live in Discord.app.
fn apps_keeping_screen_awake() -> HashSet<String> {
    screen_awake_pids().into_iter().filter_map(|(pid, _)| outer_app(&program_path(pid)?).map(String::from)).collect()
}

pub fn keeps_screen_on(app: &str) -> bool {
    app_pid(app)
        .and_then(program_path)
        .and_then(|program| outer_app(&program).map(String::from))
        .is_some_and(|path| apps_keeping_screen_awake().contains(&path))
}

/// The path of the .app a program connected to the audio system belongs to.
fn app_path(process: u32) -> Option<String> {
    let pid = number(process, b"ppid")? as i32;
    outer_app(&program_path(pid)?).map(String::from)
}

fn program_path(pid: i32) -> Option<String> {
    let mut buffer = [0u8; 4096]; // PROC_PIDPATHINFO_MAXSIZE
    let length = unsafe { proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (length > 0).then(|| String::from_utf8_lossy(&buffer[..length as usize]).into_owned())
}

/// The outermost .app: helpers live inside their app.
fn outer_app(program: &str) -> Option<&str> {
    program.find(".app/").map(|end| &program[..end + ".app".len()])
}

/// For the log, which you may send to us: no folders, and the other apps aren't named.
fn no_screen(app: Option<&str>, others: usize) -> String {
    let name = app.and_then(|path| std::path::Path::new(path).file_stem()?.to_str()).unwrap_or("not an app");
    format!("it keeps no screen on ({name}). Apps that keep it on: {others}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_has_no_folders() {
        assert_eq!(no_screen(Some("/Users/anna/Applications/Prime Video.app"), 2), "it keeps no screen on (Prime Video). Apps that keep it on: 2");
        assert_eq!(no_screen(None, 0), "it keeps no screen on (not an app). Apps that keep it on: 0");
    }

    #[test]
    fn only_the_programs_that_can_change_something_are_asked() {
        let sources = [("com.hnc.Discord".to_string(), true)];
        assert_eq!(worth_asking("com.hnc.Discord.helper.Renderer", &sources), (true, true));
        for program in ["com.spotify.client", "com.apple.Music", SYSTEM_SOUNDS] {
            assert_eq!(worth_asking(program, &sources), (true, false), "{program}");
        }
        for program in ["com.apple.CoreSpeech", "org.mozilla.firefox", "com.spotify.clientele", "net.whatsapp.WhatsApp"] {
            assert_eq!(worth_asking(program, &sources), (false, false), "{program}");
        }
    }

    #[test]
    fn helpers_live_in_their_app() {
        let app = Some("/Users/me/Library/Application Support/discord/Discord.app");
        assert_eq!(outer_app("/Users/me/Library/Application Support/discord/Discord.app/Contents/MacOS/Discord"), app);
        assert_eq!(outer_app("/Users/me/Library/Application Support/discord/Discord.app/Contents/Frameworks/Discord Helper.app/Contents/MacOS/Discord Helper"), app);
        assert_eq!(outer_app("/usr/bin/caffeinate"), None);
    }

    /// Keeps the screen on for a moment: run with `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn sees_who_keeps_the_screen_on() {
        let mut child = std::process::Command::new("caffeinate").args(["-d", "-t", "5"]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let age = screen_awake_pids().into_iter().find(|&(pid, _)| pid == child.id() as i32).map(|(_, age)| age);
        child.kill().unwrap();
        assert!(age.is_some_and(|age| (0.1..2.0).contains(&age)), "{age:?}");
    }

    /// Finder is always open: run with `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn knows_which_apps_are_open() {
        assert!(app_pid("com.apple.finder").is_some());
        assert_eq!(app_pid("com.example.nothing"), None);
    }

    /// The path of every program connected to the audio system: run with `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn lists_the_app_of_every_program() {
        for process in processes() {
            println!("{:?} → {:?}", bundle_id(process), app_path(process));
        }
        println!("screen on: {:?}", apps_keeping_screen_awake());
    }
}
