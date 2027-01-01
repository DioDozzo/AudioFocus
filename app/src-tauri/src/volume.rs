// Volume per app, and listening to apps to notice when they are muted. Every change goes to one
// thread, because setting up a tap can take 2 s (measured on Bluetooth headphones): neither the
// settings window nor the ears ever wait.
// The first tap makes macOS ask for the audio permission, and with it macOS shows its purple dot in
// the menu bar. So the first tap is always the one of a volume you lower: we listen to apps only once
// the permission has worked, in this run or an earlier one.
use crate::apps::same_app;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn af_tap_start(bundle_ids: *const *const c_char, count: i32, gain: f32, meter_only: i32, status: *mut i32) -> *mut c_void;
    fn af_tap_set_gain(tap: *mut c_void, gain: f32);
    fn af_tap_silence(tap: *mut c_void, heard: *mut i32) -> f64;
    fn af_tap_stop(tap: *mut c_void);
}

/// At 100% there is no tap: the app plays as if AudioFocus wasn't there.
pub fn is_full(volume: f32) -> bool {
    volume >= 0.995
}

pub fn set(app: &str, volume: f32) {
    let _ = mixer().send(Change::Volume(app.to_string(), volume.clamp(0.0, 1.0)));
}

/// Start or stop listening to an app, to notice when it is muted.
pub fn listen(app: &str, on: bool) {
    let _ = mixer().send(Change::Listen(app.to_string(), on));
}

/// How long this app has been sending only exact zeros, in seconds: muted, or silent. None if we can't
/// tell: without the permission a tap gives only zeros, so nothing counts before real sound came
/// through a tap once.
pub fn silence(app: &str) -> Option<f64> {
    let (silence, real_sound) = {
        let taps = TAPS.lock().unwrap();
        let tap = taps.get(&(app.to_string(), Kind::Listen)).or_else(|| taps.get(&(app.to_string(), Kind::Volume)));
        let tap = tap?;
        tap_heard(tap.handle.0)
    };
    if real_sound {
        permission_works();
    }
    PERMISSION_WORKS.load(Ordering::Relaxed).then_some(silence)
}

/// Real sound came through a tap in this run. Only in memory: if you take the permission back, taps
/// give zeros again and nothing may look muted.
static PERMISSION_WORKS: AtomicBool = AtomicBool::new(false);

/// The permission worked in an earlier run (from the settings).
static ALLOWED_BEFORE: AtomicBool = AtomicBool::new(false);

/// Called when the permission works for the first time in a build: to remember it in the settings.
static ON_ALLOWED: OnceLock<Box<dyn Fn(Option<String>) + Send + Sync>> = OnceLock::new();

/// At start: the build whose permission worked last, and what to do when it works in another one.
pub fn allowed_before(build: Option<&str>, on_allowed: impl Fn(Option<String>) + Send + Sync + 'static) {
    ALLOWED_BEFORE.store(is_this_build(build, signature().as_deref()), Ordering::Relaxed);
    let _ = ON_ALLOWED.set(Box::new(on_allowed));
}

/// macOS gives the permission to a signature. A build with another one doesn't have it: listening would show
/// the request to someone who is only watching a video.
fn is_this_build(allowed: Option<&str>, this: Option<&str>) -> bool {
    allowed.is_some() && allowed == this
}

fn signature() -> Option<String> {
    unsafe extern "C" {
        fn af_signature(buffer: *mut c_char, size: i32) -> i32;
    }
    let mut buffer = [0 as c_char; 1024];
    let ok = unsafe { af_signature(buffer.as_mut_ptr(), buffer.len() as i32) } != 0;
    ok.then(|| unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_string_lossy().into_owned())
}

/// We may listen to apps: asking for the permission there would show the request, and then the purple
/// dot, to someone who never lowered a volume.
pub fn may_listen() -> bool {
    may_listen_with(ALLOWED_BEFORE.load(Ordering::Relaxed), PERMISSION_WORKS.load(Ordering::Relaxed))
}

fn may_listen_with(allowed_before: bool, works_now: bool) -> bool {
    allowed_before || works_now
}

fn permission_works() {
    if PERMISSION_WORKS.swap(true, Ordering::Relaxed) || ALLOWED_BEFORE.swap(true, Ordering::Relaxed) {
        return;
    }
    log!("the audio permission works: from now on AudioFocus also listens to apps");
    // Not here: the caller may be in the middle of something that the settings wait for
    if let Some(remember) = ON_ALLOWED.get() {
        std::thread::spawn(move || remember(signature()));
    }
}

const NOT_ALLOWED: &str = "macOS doesn't let AudioFocus change this volume yet, so it stays at 100%. Allow it in \
    System Settings → Privacy & Security → Screen & System Audio Recording, then open AudioFocus again.";

/// True if macOS seems to refuse the permission: an app plays and we get only zeros.
pub fn not_allowed() -> bool {
    ERRORS.lock().unwrap().values().any(|e| e == NOT_ALLOWED)
}

/// Why lowering an app didn't work, to show it in the window.
pub fn error(app: &str) -> Option<String> {
    ERRORS.lock().unwrap().get(app).cloned()
}

static ERRORS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

enum Change {
    Volume(String, f32),
    Listen(String, bool),
}

impl Change {
    fn apply(self) {
        match self {
            Change::Volume(app, volume) => change(&app, Kind::Volume, volume),
            Change::Listen(app, on) => change(&app, Kind::Listen, if on { 1.0 } else { -1.0 }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Volume,
    Listen,
}

struct Handle(*mut c_void);
// SAFETY: the tap is made for any thread, and it is freed only after it left TAPS
unsafe impl Send for Handle {}

struct Tap {
    handle: Handle,
    volume: f32,
    /// False until real sound came through: the app still plays by itself, at full volume
    in_charge: bool,
}

/// Every tap running now. Started and stopped only by the mixer thread, outside the lock.
static TAPS: LazyLock<Mutex<HashMap<(String, Kind), Tap>>> = LazyLock::new(Default::default);

fn mixer() -> &'static Sender<Change> {
    static MIXER: OnceLock<Sender<Change>> = OnceLock::new();
    MIXER.get_or_init(|| {
        let (tx, rx) = channel::<Change>();
        std::thread::spawn(move || {
            let mut output = crate::devices::default_output();
            loop {
                // With no app to lower or to listen to there is nothing to look after
                if TAPS.lock().unwrap().is_empty() && FAILED.lock().unwrap().is_empty() {
                    let Ok(next) = rx.recv() else { return };
                    output = crate::devices::default_output(); // it may have changed meanwhile
                    next.apply();
                    continue;
                }
                let waiting = TAPS.lock().unwrap().iter().any(|((_, kind), t)| *kind == Kind::Volume && !t.in_charge);
                match rx.recv_timeout(Duration::from_millis(if waiting { 50 } else { 1000 })) {
                    Ok(next) => next.apply(),
                    Err(RecvTimeoutError::Timeout) => {
                        // A tap plays on one device: new headphones → set every tap up again
                        let now = crate::devices::default_output();
                        if now != output {
                            output = now;
                            let all: Vec<_> = TAPS.lock().unwrap().drain().collect();
                            log!("output device changed: restarting {} taps", all.len());
                            for ((app, kind), tap) in all {
                                unsafe { af_tap_stop(tap.handle.0) };
                                change(&app, kind, tap.volume);
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                try_again(Instant::now(), start_tap);
                take_charge(tap_heard);
            }
        });
        tx
    })
}

/// What a tap has heard: for how many seconds only zeros, and whether real sound ever came.
type Heard = fn(*mut c_void) -> (f64, bool);

fn tap_heard(tap: *mut c_void) -> (f64, bool) {
    let mut heard = 0;
    (unsafe { af_tap_silence(tap, &mut heard) }, heard != 0)
}

/// The apps you lowered before we knew that macOS lets us: now we only listen to them, and they play at
/// full volume. Lower each one as soon as its sound reaches us. Only zeros may be a refused permission, or a
/// muted video: the window says it, but we don't forget a permission that worked in this build.
fn take_charge(heard: Heard) {
    let waiting: Vec<(String, *mut c_void)> = TAPS
        .lock()
        .unwrap()
        .iter()
        .filter(|((_, kind), tap)| *kind == Kind::Volume && !tap.in_charge)
        .map(|((app, _), tap)| (app.clone(), tap.handle.0))
        .collect();
    for (app, handle) in waiting {
        // Valid outside the lock: only this thread stops taps
        let (silence, real_sound) = heard(handle);
        if !real_sound {
            let refused = silence >= MUTED_LONG_ENOUGH && !PERMISSION_WORKS.load(Ordering::Relaxed);
            if refused && ERRORS.lock().unwrap().insert(app.clone(), NOT_ALLOWED.into()).is_none() {
                log!("{app}: only zeros, macOS didn't give the permission");
                crate::volume_menu::refresh();
            }
            continue;
        }
        log!("{app}: its sound arrives, lowering it");
        permission_works();
        ERRORS.lock().unwrap().remove(&app);
        let Some(tap) = TAPS.lock().unwrap().remove(&(app.clone(), Kind::Volume)) else { continue };
        unsafe { af_tap_stop(tap.handle.0) };
        change(&app, Kind::Volume, tap.volume);
    }
}

/// Seconds of zeros from an app that plays, before saying that the permission is missing.
const MUTED_LONG_ENOUGH: f64 = 2.0;

/// Volume taps: `volume` 0...1, at 100% none. Listening taps: 1 = on, -1 = off.
fn change(app: &str, kind: Kind, volume: f32) {
    change_with(app, kind, volume, start_tap);
}

/// How to start a tap: which programs, its gain, and whether it only listens. The error says whether trying
/// again may help.
type Start = fn(&[String], f32, bool) -> Result<*mut c_void, (String, bool)>;

fn start_tap(ids: &[String], gain: f32, only_listen: bool) -> Result<*mut c_void, (String, bool)> {
    let c_ids: Vec<CString> = ids.iter().filter_map(|id| CString::new(id.as_str()).ok()).collect();
    let pointers: Vec<*const c_char> = c_ids.iter().map(|c| c.as_ptr()).collect();
    let mut status = 0i32;
    let handle = unsafe { af_tap_start(pointers.as_ptr(), pointers.len() as i32, gain, only_listen as i32, &mut status) };
    if !handle.is_null() {
        return Ok(handle);
    }
    Err(match status {
        -1 => ("needs macOS 26 or newer".to_string(), false),
        -2 => ("no output device".to_string(), true),
        s => (format!("macOS said no (error {s})"), true),
    })
}

/// The taps that didn't start, e.g. because new headphones weren't ready yet.
static FAILED: LazyLock<Mutex<HashMap<(String, Kind), Failed>>> = LazyLock::new(Default::default);

struct Failed {
    volume: f32,
    at: Instant,
    why: String,
}

const TRY_AGAIN_AFTER: Duration = Duration::from_secs(3);

fn try_again(now: Instant, start: Start) {
    let failed: Vec<_> = FAILED.lock().unwrap().iter()
        .filter(|(_, tap)| now >= tap.at + TRY_AGAIN_AFTER)
        .map(|((app, kind), tap)| (app.clone(), *kind, tap.volume))
        .collect();
    for (app, kind, volume) in failed {
        change_with(&app, kind, volume, start);
    }
}

fn change_with(app: &str, kind: Kind, volume: f32, start: Start) {
    let key = (app.to_string(), kind);
    let stop = match kind {
        Kind::Volume => is_full(volume),
        Kind::Listen => volume < 0.0,
    };
    if stop {
        FAILED.lock().unwrap().remove(&key);
        let removed = TAPS.lock().unwrap().remove(&key);
        if let Some(tap) = removed {
            unsafe { af_tap_stop(tap.handle.0) };
            log!("{kind:?} {app}: tap removed");
        }
        if kind == Kind::Volume {
            ERRORS.lock().unwrap().remove(app);
        }
        return;
    }
    if let Some(tap) = TAPS.lock().unwrap().get_mut(&key) {
        if kind == Kind::Volume {
            unsafe { af_tap_set_gain(tap.handle.0, volume) };
            tap.volume = volume;
        }
        return;
    }
    // The app and its helpers connected to the audio system now, playing or not
    let mut ids = vec![app.to_string()];
    for id in crate::sound_sources::programs_connected() {
        if same_app(app, &id) && !ids.contains(&id) {
            ids.push(id);
        }
    }
    let started = Instant::now();
    let in_charge = kind == Kind::Volume && PERMISSION_WORKS.load(Ordering::Relaxed);
    let gain = if kind == Kind::Listen { 1.0 } else { volume };
    let handle = match start(&ids, gain, !in_charge) {
        Ok(handle) => handle,
        Err((why, may_work_later)) => {
            let mut failed = FAILED.lock().unwrap();
            let before = failed.remove(&key);
            if before.is_none_or(|before| before.why != why) {
                log!("{kind:?} {app}: {why}");
            }
            if may_work_later {
                failed.insert(key, Failed { volume, at: Instant::now(), why: why.clone() });
            }
            if kind == Kind::Volume {
                ERRORS.lock().unwrap().insert(app.to_string(), why);
            }
            return;
        }
    };
    FAILED.lock().unwrap().remove(&key);
    let waiting = if kind == Kind::Volume && !in_charge { ", waiting for its sound" } else { "" };
    log!("{kind:?} {app}: {}%, tap on {ids:?} in {:?}{waiting}", (gain * 100.0).round(), started.elapsed());
    if kind == Kind::Volume {
        ERRORS.lock().unwrap().remove(app);
    }
    TAPS.lock().unwrap().insert(key, Tap { handle: Handle(handle), volume, in_charge });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listens_to_apps_only_once_the_permission_worked() {
        assert!(!may_listen_with(false, false), "never: the request would come without lowering a volume");
        assert!(may_listen_with(false, true), "you just allowed it");
        assert!(may_listen_with(true, false), "allowed in an earlier run");
    }

    #[test]
    fn the_permission_belongs_to_the_build_that_got_it() {
        let this = signature().expect("every program on a Mac is signed");
        println!("{this}");
        assert_eq!(signature().as_ref(), Some(&this));
        assert!(is_this_build(Some(&this), Some(&this)));
        assert!(!is_this_build(Some("cdhash H\"0123\""), Some(&this)), "you updated AudioFocus");
        assert!(!is_this_build(None, Some(&this)), "never allowed");
        assert!(!is_this_build(None, None));
    }

    #[test]
    fn a_volume_that_macos_refuses_for_a_moment_comes_back() {
        const REFUSED: Start = |_, _, _| Err(("not ready".into(), true));
        const TOO_OLD: Start = |_, _, _| Err(("needs macOS 26 or newer".into(), false));
        const READY: Start = |_, _, _| Ok(std::ptr::without_provenance_mut(8)); // never used
        let (app, other) = ("com.example.refused", "com.example.not-this-mac");
        let running = |app: &str, kind| TAPS.lock().unwrap().get(&(app.to_string(), kind)).map(|tap| tap.volume);
        change_with(app, Kind::Volume, 0.3, REFUSED);
        change_with(app, Kind::Listen, 1.0, REFUSED);
        change_with(other, Kind::Volume, 0.3, TOO_OLD);
        assert_eq!(error(app).as_deref(), Some("not ready"));

        let later = Instant::now() + TRY_AGAIN_AFTER;
        try_again(Instant::now(), READY);
        assert_eq!(running(app, Kind::Volume), None, "too soon");
        try_again(later, REFUSED);
        try_again(later + TRY_AGAIN_AFTER, READY);
        assert_eq!(running(app, Kind::Volume), Some(0.3));
        assert_eq!(running(app, Kind::Listen), Some(1.0));
        assert_eq!(error(app), None);
        assert_eq!(running(other, Kind::Volume), None);

        // You put it back to 100% while it was refused: nothing left to try
        TAPS.lock().unwrap().retain(|(id, _), _| id != app);
        change_with(app, Kind::Volume, 0.3, REFUSED);
        change_with(app, Kind::Volume, 1.0, REFUSED);
        try_again(later + TRY_AGAIN_AFTER * 9, READY);
        assert_eq!(running(app, Kind::Volume), None);
    }

    /// Firefox is lowered, and the first thing it plays is a muted video: the same zeros as without the permission.
    #[test]
    fn a_muted_video_does_not_take_the_permission_away() {
        const FIREFOX: usize = 16;
        const READY: Start = |_, _, _| Ok(std::ptr::without_provenance_mut(FIREFOX)); // never used
        const ZEROS: Heard = |tap| (if tap.addr() == FIREFOX { 3.0 } else { 0.0 }, false);
        let app = "com.example.muted";
        ALLOWED_BEFORE.store(true, Ordering::Relaxed);
        change_with(app, Kind::Volume, 0.5, READY);
        take_charge(ZEROS);
        assert_eq!(error(app).as_deref(), Some(NOT_ALLOWED), "it may be that: the window says it");
        assert!(may_listen(), "but the other apps are still listened to");
        TAPS.lock().unwrap().retain(|(id, _), _| id != app);
        ERRORS.lock().unwrap().remove(app);
    }

    /// Sets real taps up on an app that doesn't exist (so nothing changes for you) and removes them.
    /// Run with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn taps_start_and_stop() {
        let app = "com.example.nothing";
        change(app, Kind::Volume, 0.3);
        assert!(error(app).is_none(), "{:?}", error(app));
        let devices = crate::devices::list();
        assert!(!devices.iter().any(|d| d.name.contains("AudioFocus")), "our own device is in the list: {devices:?}");
        change(app, Kind::Volume, 0.5);
        assert_eq!(TAPS.lock().unwrap()[&(app.to_string(), Kind::Volume)].volume, 0.5);
        change(app, Kind::Listen, 1.0);
        assert_eq!(silence(app), None, "nothing was ever heard: never muted");
        change(app, Kind::Volume, 1.0);
        change(app, Kind::Listen, -1.0);
        assert!(TAPS.lock().unwrap().is_empty());
    }
}
