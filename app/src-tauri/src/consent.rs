// macOS asks you once for each app whether AudioFocus may control it ("AudioFocus wants to control Spotify").
// The request comes only when AudioFocus has something to pause there, and it waits for your answer: an
// osascript that asks by itself would close it when we give up on it.
use crate::state::Told;
use std::collections::{HashMap, HashSet};
use std::ffi::{CString, c_char};
use std::sync::{LazyLock, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Consent {
    Allowed,
    Refused,
    /// macOS hasn't asked you yet, or it's asking you now
    Undecided,
}

/// macOS lets AudioFocus ask this app something, as far as we know. It never shows the request.
pub fn may_ask(app: &str) -> bool {
    !matches!(check(app), Some(Consent::Refused | Consent::Undecided))
}

/// Can take 0.1 s. None if macOS can't tell, e.g. because the app is closed.
pub fn check(app: &str) -> Option<Consent> {
    let consent = meaning(may_control(app, false));
    if let Some(consent) = consent {
        remember(app, consent);
    }
    consent
}

/// Before a command: `Ok` if it can go. Otherwise what came of it; `ask` shows you the request.
pub fn before_command(consent: Option<Consent>, ask: impl FnOnce()) -> Result<(), Told> {
    match consent {
        Some(Consent::Refused) => Err(Told::Failed),
        Some(Consent::Undecided) => {
            ask();
            Err(Told::NoAnswer)
        }
        Some(Consent::Allowed) | None => Ok(()),
    }
}

/// Shows the request, once until AudioFocus starts again. It doesn't wait for your answer.
pub fn ask(app: &str) {
    static ASKED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    if !ASKED.lock().unwrap().insert(app.to_string()) {
        return;
    }
    log!("{app}: macOS asks whether AudioFocus may control it");
    let app = app.to_string();
    std::thread::spawn(move || {
        let consent = meaning(may_control(&app, true));
        log!("{app}: may AudioFocus control it? {consent:?}");
        if let Some(consent) = consent {
            remember(&app, consent);
        }
    });
}

/// What we knew last: a closed app can't be asked about.
static KNOWN: LazyLock<Mutex<HashMap<String, Consent>>> = LazyLock::new(Default::default);
static ON_CHANGE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// `changed` is called when you allow or refuse an app, so the window shows it.
pub fn on_change(changed: impl Fn() + Send + Sync + 'static) {
    let _ = ON_CHANGE.set(Box::new(changed));
}

/// You may come back from System Settings. Not on the main thread: 0.1 s for each app.
pub fn look_again() {
    for app in controlled() {
        check(app);
    }
}

pub fn refused_apps() -> Vec<&'static str> {
    controlled().filter(|app| refused(app)).collect()
}

/// The apps that get AppleScript commands from us.
fn controlled() -> impl Iterator<Item = &'static str> {
    let films = crate::films::FILMS.iter().filter(|film| matches!(film.how, crate::films::How::AppleScript { .. }));
    crate::music::PLAYERS.iter().map(|player| player.bundle_id()).chain(films.map(|film| film.id))
}

fn refused(app: &str) -> bool {
    KNOWN.lock().unwrap().get(app) == Some(&Consent::Refused)
}

fn remember(app: &str, consent: Consent) {
    let was_refused = KNOWN.lock().unwrap().insert(app.to_string(), consent) == Some(Consent::Refused);
    if was_refused != (consent == Consent::Refused)
        && let Some(changed) = ON_CHANGE.get()
    {
        changed();
    }
}

fn may_control(app: &str, ask: bool) -> i32 {
    unsafe extern "C" {
        fn af_may_control(bundle_id: *const c_char, ask: i32) -> i32;
    }
    CString::new(app).map_or(-1, |app| unsafe { af_may_control(app.as_ptr(), ask as i32) })
}

fn meaning(status: i32) -> Option<Consent> {
    match status {
        0 => Some(Consent::Allowed),
        -1743 => Some(Consent::Refused),
        -1744 => Some(Consent::Undecided),
        _ => None, // e.g. -600, the app is closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn what_macos_says() {
        assert_eq!(meaning(0), Some(Consent::Allowed));
        assert_eq!(meaning(-1743), Some(Consent::Refused));
        assert_eq!(meaning(-1744), Some(Consent::Undecided));
        assert_eq!(meaning(-600), None, "the app is closed");
    }

    #[test]
    fn a_command_waits_for_your_answer_and_stops_after_a_no() {
        let asked = Cell::new(0);
        let before = |consent| before_command(consent, || asked.set(asked.get() + 1));
        assert_eq!(before(Some(Consent::Undecided)), Err(Told::NoAnswer), "tried again until you answer");
        assert_eq!(asked.get(), 1);
        assert_eq!(before(Some(Consent::Refused)), Err(Told::Failed));
        assert_eq!(before(Some(Consent::Allowed)), Ok(()));
        assert_eq!(before(None), Ok(()), "macOS can't tell: the command will");
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_closed_app_is_no_answer() {
        assert_eq!(check("com.example.not-there"), None);
        assert!(!refused("com.example.not-there"));
    }
}
