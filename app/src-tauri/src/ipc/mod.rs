#[cfg(unix)]
#[path = "unix.rs"] mod platform;
#[cfg(windows)]
#[path = "windows.rs"] mod platform;


use crate::{events, grace::{self, After}, state::{Browser, Hub}};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub use platform::{already_running, connect, listen};
#[cfg(target_os = "macos")]
pub use platform::stop_listening;

/// One direction of a bridge connection: a socket on Mac, a named pipe on Windows.
pub type Writer = Box<dyn Write + Send>;
pub type Reader = Box<dyn Read + Send>;
/// The bridges connected now, one per open browser.
pub type Clients = Arc<Mutex<Vec<Writer>>>;

/// Also forgets the bridges that have closed. Returns how many are connected.
pub fn send_to_extensions(clients: &Clients, json: &str) -> usize {
    let mut clients = clients.lock().unwrap();
    clients.retain_mut(|stream| writeln!(stream, "{json}").is_ok());
    log!("to extension ({} connected): {json}", clients.len());
    clients.len()
}

/// So the settings can say you have the extension in a browser also while that browser is closed.
fn remember(hub: &Hub, browser: Browser) {
    let version = browser.version.unwrap_or_default();
    let mut state = hub.state.lock().unwrap();
    if state.extensions.get(&browser.name) == Some(&version) {
        return;
    }
    state.extensions.insert(browser.name, version);
    crate::settings::save_state(&state);
}

fn read_events(reader: impl Read, hub: &Hub, connection: u64) {
    let mut sound = Sound::default();
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        let message = serde_json::from_str::<serde_json::Value>(&line).ok();
        let text = |key: &str| message.as_ref()?.get(key)?.as_str().map(str::to_string);
        match text("event").as_deref() {
            // The bridge says which browser started it, then the extension says its version
            Some("bridge.hello") => {
                let name = text("browser").unwrap_or_else(|| "Browser".into());
                log!("browser connected: {name}");
                hub.browsers.lock().unwrap().insert(connection, Browser { name, version: None });
                hub.changed();
            }
            Some("browser.hello") => {
                let version = text("version");
                log!("extension version: {version:?}");
                let mut browsers = hub.browsers.lock().unwrap();
                let browser = browsers
                    .entry(connection)
                    .or_insert_with(|| Browser { name: "Browser".into(), version: None });
                browser.version = version;
                let seen = browser.clone();
                drop(browsers);
                remember(hub, seen);
                hub.changed();
                hub.tell_browsers_if_on();
            }
            Some(event) => {
                log!("from bridge: {event}");
                let hold = message.as_ref().and_then(|m| m.get("hold")?.as_u64());
                sound.heard(event, hold);
                events::handle(event, hold, hub);
            }
            None => log!("unexpected from bridge: {line}"),
        }
    }
    let closed = hub.browsers.lock().unwrap().remove(&connection);
    let Some(closed) = closed else { return };
    hub.changed();
    if sound.on() {
        closed_while_playing(closed.name, hub);
    }
}

/// An extension that was updated connects again at once, and can say that its video goes on.
const CONNECTS_AGAIN_WITHIN: Duration = Duration::from_secs(3);

/// It crashed, or you quit it: nobody tells us that its video is over. A new connection of the same browser
/// proves nothing: macOS's Force Quit closes the extension first, and the browser starts it again before it
/// closes too. So the browsers are asked, like after every sound that ends.
fn closed_while_playing(browser: String, hub: &Hub) {
    let hub = hub.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CONNECTS_AGAIN_WITHIN);
        log!("{browser} closed while a video played in it: does something still play?");
        grace::schedule(After::VideoPaused, &hub);
    });
}

/// Whether you hear something in a browser, from what its extension says: the number of the order it started
/// with, which is the time in milliseconds.
#[derive(Default)]
struct Sound(Option<u64>);

impl Sound {
    fn heard(&mut self, event: &str, hold: Option<u64>) {
        match event {
            "browser.becameAudible" | "browser.mediaUnmuted" => self.0 = hold.or(self.0).or(Some(0)),
            "browser.mediaPausedByUser" | "browser.mediaEnded" | "browser.mediaMuted" | "browser.nothingToResume" => self.0 = None,
            // Another tab that starts pauses this video with its own number: then that one is what you hear
            "browser.videoHeld" if hold > self.0 => self.0 = None,
            _ => {}
        }
    }

    fn on(&self) -> bool {
        self.0.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sounds_after(events: &[(&str, Option<u64>)]) -> bool {
        let mut sound = Sound::default();
        for (event, hold) in events {
            sound.heard(event, *hold);
        }
        sound.on()
    }

    #[test]
    fn a_browser_sounds_while_its_video_plays() {
        let start = ("browser.becameAudible", Some(10));
        assert!(!sounds_after(&[]));
        assert!(sounds_after(&[start]));
        assert!(sounds_after(&[("browser.becameAudible", None)]), "a web game has no number");
        for stop in ["browser.mediaPausedByUser", "browser.mediaEnded", "browser.mediaMuted", "browser.nothingToResume"] {
            assert!(!sounds_after(&[start, (stop, None)]), "{stop}");
        }
        assert!(sounds_after(&[start, ("browser.mediaMuted", None), ("browser.mediaUnmuted", Some(20))]));
    }

    #[test]
    fn a_video_paused_by_a_call_is_silent_but_one_paused_by_another_tab_leaves_that_tab_playing() {
        let tab1 = ("browser.becameAudible", Some(10));
        assert!(!sounds_after(&[tab1, ("browser.videoHeld", Some(20))]), "the order of the call is newer");
        assert!(sounds_after(&[tab1, ("browser.becameAudible", Some(20)), ("browser.videoHeld", Some(20))]));
    }
}
