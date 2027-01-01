// The volume of the system's own sounds: the "Alert volume" of System Settings → Sound. macOS keeps it, so
// it stays the same when AudioFocus closes, and it needs no permission. Each command takes about
// 0.25 s (measured 14 Dec): never on the main thread.
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The row of the volume lists that is always there: an ID in place of an app's bundle ID, and its name
pub const ID: &str = "system-sounds";
pub const NAME: &str = "System sounds";

/// The last one we know, 0...100, and the one still to send to macOS while you move the slider.
static KNOWN: Mutex<(i32, Option<i32>)> = Mutex::new((100, None));

/// How many times you moved it.
static MOVES: AtomicU32 = AtomicU32::new(0);

/// 0...1, without asking macOS.
pub fn known() -> f32 {
    KNOWN.lock().unwrap().0 as f32 / 100.0
}

/// For the window, which asks again and again: what we know, and now and then we ask macOS meanwhile. Only while you
/// see the window: each time starts a program.
pub fn known_and_look(window_open: bool) -> f32 {
    const EVERY: Duration = Duration::from_secs(5);
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if window_open && last.is_none_or(|at| at.elapsed() > EVERY) {
        *last = Some(Instant::now());
        std::thread::spawn(look);
    }
    known()
}

/// Ask macOS: you may have changed it in System Settings. True if it is different from what we knew.
pub fn look() -> bool {
    let moves = MOVES.load(Ordering::SeqCst);
    let Some(volume) = run("alert volume of (get volume settings)").and_then(|v| v.parse().ok()) else { return false };
    let mut known = KNOWN.lock().unwrap();
    // If you moved it meanwhile, or the last move isn't there yet, the answer is an old one
    if known.1.is_some() || moves != MOVES.load(Ordering::SeqCst) || known.0 == volume {
        return false;
    }
    known.0 = volume;
    true
}

/// While you drag there are many changes: only the last one matters.
pub fn set(volume: f32) {
    let volume = (volume * 100.0).round() as i32;
    let sending = {
        let mut known = KNOWN.lock().unwrap();
        MOVES.fetch_add(1, Ordering::SeqCst);
        known.0 = volume;
        known.1.replace(volume).is_some()
    };
    if sending {
        return;
    }
    std::thread::spawn(move || {
        let mut now = volume;
        loop {
            if run(&format!("set volume alert volume {now}")).is_none() {
                log!("System sounds: macOS didn't take {now}%");
            }
            let mut known = KNOWN.lock().unwrap();
            match known.1 {
                Some(newer) if newer != now => now = newer,
                _ => {
                    known.1 = None;
                    return;
                }
            }
        }
    });
}

fn run(script: &str) -> Option<String> {
    let out = Command::new("osascript").args(["-e", script]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes the real alert volume of this Mac for a second, then puts it back.
    /// Run with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn only_the_last_move_counts_and_macos_keeps_it() {
        let ask = || run("alert volume of (get volume settings)").unwrap().parse::<i32>().unwrap();
        let before = ask();
        KNOWN.lock().unwrap().0 = before;
        for v in [0.9, 0.7, 0.5, 0.35] {
            set(v);
        }
        std::thread::sleep(Duration::from_millis(1500));
        let (got, changed) = (ask(), look());
        set(before as f32 / 100.0);
        std::thread::sleep(Duration::from_millis(800));
        assert_eq!(ask(), before);
        assert!((34..=36).contains(&got), "{got}");
        println!("asked 35, macOS says {got}; different from what we knew: {changed}");
    }
}
