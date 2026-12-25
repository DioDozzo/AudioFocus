// Is there a newer AudioFocus? Once a day we ask GitHub for the latest release. If there is one, the
// menu bar menu and the settings window say so. When you press "Update" we download it, check that it is
// signed with our key, put it in place of this one and open again. Nothing is downloaded by itself.
use crate::settings;
use crate::state::Hub;
use serde::Serialize;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Error, UpdaterExt};

/// Where you download AudioFocus by hand. What we ask GitHub is in tauri.conf.json.
const LATEST_PAGE: &str = "https://github.com/DioDozzo/AudioFocus/releases/latest";
/// Often: the app stays open for days, and a day late is too late for a fix
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// After no answer: no internet, or no release yet
const AGAIN: Duration = Duration::from_secs(60 * 60);
/// How often we look at the clock. With `tauri dev` also at the file that pretends an update
const LOOK: Duration = Duration::from_secs(if cfg!(dev) { 2 } else { 10 * 60 });
const ANSWER_WITHIN: Duration = Duration::from_secs(15);
/// The download may be long, but not silent for this long
const SILENT_FOR: Duration = Duration::from_secs(30);

struct Found {
    version: String,
    /// None if it is only pretended
    release: Option<tauri_plugin_updater::Update>,
    step: Step,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Ready,
    /// How much of it is here, in percent. None if GitHub doesn't say how big it is
    Downloading(Option<u8>),
    Installing,
    Failed(Failure),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Failure {
    /// No internet, or GitHub doesn't answer
    Download,
    /// Not signed with our key, or signed for another version
    NotOurs,
    /// This AudioFocus can't be replaced, e.g. it runs from the disk image
    Install,
}

/// What the windows show of it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UpdateView {
    pub version: String,
    pub updating: bool,
    percent: Option<u8>,
    failed: Option<Failure>,
}

static FOUND: Mutex<Option<Found>> = Mutex::new(None);
/// The last AudioFocus closed to update, but this is still the same version
static NOT_DONE: AtomicBool = AtomicBool::new(false);

impl Step {
    fn busy(self) -> bool {
        matches!(self, Step::Downloading(_) | Step::Installing)
    }
}

impl UpdateView {
    fn new(version: &str, step: Step) -> UpdateView {
        UpdateView {
            version: version.to_string(),
            updating: step.busy(),
            percent: if let Step::Downloading(percent) = step { percent } else { None },
            failed: if let Step::Failed(why) = step { Some(why) } else { None },
        }
    }

    /// The line in the menu. The same as `updateLine` in strings.ts.
    pub fn line(&self) -> String {
        match (self.updating, self.percent) {
            (true, Some(percent)) => format!("Updating… {percent}%"),
            (true, None) => "Updating…".into(),
            (false, _) => format!("Update to {}", self.version),
        }
    }
}

impl From<&Error> for Failure {
    fn from(error: &Error) -> Failure {
        match error {
            Error::Minisign(_)
            | Error::Base64(_)
            | Error::SignatureUtf8(_)
            | Error::SignedVersionMismatch { .. }
            | Error::MissingSignedVersion => Failure::NotOurs,
            Error::Reqwest(_) | Error::Network(_) => Failure::Download,
            _ => Failure::Install,
        }
    }
}

/// The version you can update to, if there is one, and how the update is going.
pub fn view() -> Option<UpdateView> {
    FOUND.lock().unwrap().as_ref().map(|found| UpdateView::new(&found.version, found.step))
}

/// Opens the page of the new version in your browser.
pub fn open_page() {
    if let Err(e) = crate::ui::open_page(LATEST_PAGE) {
        log!("update page: {e}");
    }
}

pub fn watch(hub: Hub) {
    std::thread::spawn(move || {
        let mut next_ask = SystemTime::now();
        loop {
            // Not in the middle of an update
            if !view().is_some_and(|update| update.updating) {
                if SystemTime::now() >= next_ask {
                    let wait = match tauri::async_runtime::block_on(ask(&hub.ui)) {
                        Ok(release) => {
                            found(&hub, release.map(|release| (release.version.clone(), Some(release))));
                            EVERY
                        }
                        Err(e) => {
                            log!("update check: {e}");
                            AGAIN
                        }
                    };
                    next_ask = SystemTime::now() + wait;
                }
                if cfg!(dev) && let Some(version) = pretended() {
                    found(&hub, Some((version, None)));
                }
            }
            std::thread::sleep(LOOK);
        }
    });
}

async fn ask(app: &AppHandle) -> Result<Option<tauri_plugin_updater::Update>, Error> {
    let updater = app.updater_builder().timeout(ANSWER_WITHIN).configure_client(|client| client.read_timeout(SILENT_FOR));
    #[cfg(windows)] // there the installer opens as we close, inside `install`
    let updater = {
        let app = app.clone();
        updater.on_before_exit(move || before_closing(&app))
    };
    updater.build()?.check().await
}

fn found(hub: &Hub, now: Option<(String, Option<tauri_plugin_updater::Update>)>) {
    let changed = {
        let mut found = FOUND.lock().unwrap();
        // You pressed "Update" while GitHub was answering
        if found.as_ref().is_some_and(|found| found.step.busy()) {
            return;
        }
        let before = found.as_ref().map(|found| (found.version.clone(), found.step));
        *found = now.map(|(version, release)| {
            let new = if NOT_DONE.swap(false, Ordering::Relaxed) { Step::Failed(Failure::Install) } else { Step::Ready };
            // The same one again: the message about what went wrong stays
            let step = before.as_ref().filter(|(known, _)| *known == version).map_or(new, |(_, step)| *step);
            Found { version, release, step }
        });
        before != found.as_ref().map(|found| (found.version.clone(), found.step))
    };
    if changed {
        show(hub);
    }
}

/// In the menu and in the windows.
fn show(hub: &Hub) {
    crate::ui::show_update(&hub.ui);
    hub.changed();
}

/// False if there is nothing to go on with: no update, or one that is over.
fn go_to(step: Step) -> bool {
    let mut found = FOUND.lock().unwrap();
    let Some(found) = found.as_mut() else { return false };
    let changed = found.step != step;
    found.step = step;
    changed
}

/// "Update": downloads the new version, puts it in place of this one and opens it.
pub fn start(app: &AppHandle) {
    let hub = app.state::<Hub>().inner().clone();
    let release = {
        let mut found = FOUND.lock().unwrap();
        let Some(found) = found.as_mut().filter(|found| !found.step.busy()) else { return };
        log!("update: from {} to {}", env!("CARGO_PKG_VERSION"), found.version);
        found.step = Step::Downloading(None);
        found.release.clone()
    };
    show(&hub);
    tauri::async_runtime::spawn(async move {
        let result = match release {
            Some(release) => replace_with(&hub, release).await,
            None => Err((Failure::Download, "only pretended".to_string())),
        };
        match result {
            Ok(()) => {
                log!("update: done, opening again");
                before_closing(&hub.ui);
                hub.ui.request_restart();
            }
            Err((why, e)) => {
                log!("update: not done, {why:?}: {e}");
                // The installer didn't open (e.g. an antivirus), and our icon is already gone: start again
                #[cfg(windows)]
                if note().exists() {
                    crate::win::stop_running();
                    return hub.ui.request_restart();
                }
                go_to(Step::Failed(why));
                show(&hub);
                crate::ui::show_settings_if_closed(&hub.ui); // it says why
            }
        }
    });
}

/// On Windows it comes back only if it didn't work: the installer needs AudioFocus closed.
async fn replace_with(hub: &Hub, release: tauri_plugin_updater::Update) -> Result<(), (Failure, String)> {
    let failed = |e: Error| (Failure::from(&e), e.to_string());
    if !can_be_replaced() {
        return Err((Failure::Install, "this isn't an installed AudioFocus".into()));
    }
    let mut here = 0;
    let ui = hub.ui.clone();
    let arrives = move |size: usize, all: Option<u64>| {
        here += size as u64;
        if go_to(Step::Downloading(percent(here, all))) {
            crate::ui::show_update(&ui);
            let _ = ui.emit("update", view()); // the windows change only the button
        }
    };
    // It comes only if the signature is ours
    let file = release.download(arrives, || {}).await.map_err(failed)?;
    go_to(Step::Installing);
    show(hub);
    release.install(file).map_err(failed)
}

fn percent(here: u64, all: Option<u64>) -> Option<u8> {
    let all = all.filter(|&all| all > 0)?;
    Some((here.saturating_mul(100) / all).min(100) as u8)
}

/// With `tauri dev` the "app" would be the folder with everything Rust compiled: it would all go away.
fn can_be_replaced() -> bool {
    let installed = std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/"));
    !cfg!(dev) && (installed || !cfg!(target_os = "macos"))
}

/// For the next AudioFocus: the version you had.
fn note() -> std::path::PathBuf {
    settings::settings_path().join("updated-from")
}

/// Is this the first start after an update, also one that didn't work? Only once.
pub fn just_updated() -> bool {
    let Ok(before) = std::fs::read_to_string(note()) else { return false };
    let _ = std::fs::remove_file(note());
    log!("update: from {before} to {}", env!("CARGO_PKG_VERSION"));
    NOT_DONE.store(before == env!("CARGO_PKG_VERSION"), Ordering::Relaxed);
    true
}

/// What "Quit" does, and what the next AudioFocus needs to find.
fn before_closing(app: &AppHandle) {
    let _ = std::fs::write(note(), env!("CARGO_PKG_VERSION"));
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        crate::ipc::stop_listening(); // or the new one, which opens before we close, thinks that it's one too many
    }
    #[cfg(windows)]
    {
        crate::volume::before_closing();
        app.cleanup_before_exit(); // takes the icon away
    }
}

/// You closed the window with the message about what went wrong: next time it isn't news.
pub fn forget_failure() {
    let mut found = FOUND.lock().unwrap();
    if let Some(found) = found.as_mut() && matches!(found.step, Step::Failed(_)) {
        found.step = Step::Ready;
    }
}

/// With `tauri dev`: a file "fake-update" next to the settings, with a version in it, to see how an
/// update looks.
fn pretended() -> Option<String> {
    let text = std::fs::read_to_string(settings::settings_path().join("fake-update")).ok()?;
    let version = text.trim();
    (!version.is_empty()).then(|| version.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_menu_and_the_window_say() {
        let view = |step| UpdateView::new("0.9.1", step);
        assert_eq!(view(Step::Ready).line(), "Update to 0.9.1");
        assert_eq!(view(Step::Downloading(None)).line(), "Updating…");
        assert_eq!(view(Step::Downloading(Some(40))).line(), "Updating… 40%");
        assert_eq!(view(Step::Installing).line(), "Updating…");
        assert_eq!(view(Step::Failed(Failure::Download)).line(), "Update to 0.9.1", "you can try again");
        assert!(view(Step::Downloading(None)).updating && view(Step::Installing).updating);
        assert!(!view(Step::Ready).updating && !view(Step::Failed(Failure::Install)).updating);
        let failed = serde_json::to_value(view(Step::Failed(Failure::NotOurs))).unwrap();
        assert_eq!(failed["failed"], "not-ours", "the name that main.ts knows");
    }

    #[test]
    fn how_much_is_here() {
        assert_eq!(percent(0, Some(200)), Some(0));
        assert_eq!(percent(81, Some(200)), Some(40));
        assert_eq!(percent(200, Some(200)), Some(100));
        assert_eq!(percent(300, Some(200)), Some(100), "more than they said");
        assert_eq!(percent(300, None), None);
        assert_eq!(percent(300, Some(0)), None);
    }

    #[test]
    fn the_message_says_what_went_wrong() {
        let mismatch = Error::SignedVersionMismatch { signed: "0.9.0".into(), announced: "0.9.1".into() };
        assert_eq!(Failure::from(&mismatch), Failure::NotOurs, "an old AudioFocus that says it's new");
        assert_eq!(Failure::from(&Error::MissingSignedVersion), Failure::NotOurs);
        assert_eq!(Failure::from(&Error::Network("404".into())), Failure::Download);
        assert_eq!(Failure::from(&Error::TempDirNotOnSameMountPoint), Failure::Install, "it runs from the disk image");
    }

    /// The addresses and keys of the tests must never get into the AudioFocus you download.
    #[test]
    fn only_our_releases_on_github() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let updater = config["plugins"]["updater"].as_object().unwrap();
        assert_eq!(
            updater["endpoints"],
            serde_json::json!(["https://github.com/DioDozzo/AudioFocus/releases/latest/download/latest.json"])
        );
        assert_eq!(updater["requireSignedVersion"], true, "or an old one could pass for new");
        assert!(updater["pubkey"].as_str().is_some_and(|key| key.len() > 100));
        assert!(!updater.keys().any(|key| key.starts_with("dangerous") || key == "allowDowngrades"));
    }
}
