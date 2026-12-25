// Tells Firefox, Arc, Chrome and Edge where the bridge is (the "native messaging host" file).
// Written at every start, so it always points at the app running now.
use std::path::{Path, PathBuf};

const HOST_NAME: &str = "audiofocus"; // must match connectNative("audiofocus") in background.js
// must match the id in manifest.json. Not audiofocus@tinaz.space: Firefox Add-ons never takes back an id once deleted
const EXTENSION_ID: &str = "extension@audiofocus.tinaz.space";

/// Arc/Chrome/Edge: every store gives the extension an id of its own, and the app takes all of them in every browser,
/// because you can also install it in Edge and Arc from the Chrome Web Store.
const CHROMIUM_EXTENSIONS: &[&str] = &[
    "chrome-extension://fgigmndllofknjnbjkjjgkiogboibnnd/", // "Load unpacked": it comes from "key" in manifest.json
    "chrome-extension://ehdolakgddfegbkplblemahkmgdfapkh/", // Edge Add-ons
    "chrome-extension://jgleneipefeofljhhomadooabhlipmlf/", // Chrome Web Store
];

/// The browsers the extension works in: the name of the program, its bundle ID and its folder.
#[cfg(target_os = "macos")]
const BROWSERS: [(&str, &str, &str); 4] = [
    ("Firefox", "org.mozilla.firefox", "Mozilla"),
    ("Google Chrome", "com.google.Chrome", "Google/Chrome"),
    ("Microsoft Edge", "com.microsoft.edgemac", "Microsoft Edge"),
    ("Arc", "company.thebrowser.Browser", "Arc/User Data"),
];

/// All of them, and if they are on this computer.
#[cfg(target_os = "macos")]
pub fn browsers() -> Vec<(&'static str, bool)> {
    unsafe extern "C" {
        fn af_is_installed(bundle_id: *const std::ffi::c_char) -> i32;
    }
    let installed = |id: &str| std::ffi::CString::new(id).is_ok_and(|id| unsafe { af_is_installed(id.as_ptr()) } == 1);
    BROWSERS.iter().map(|&(name, id, _)| (name, installed(id))).collect()
}

#[cfg(windows)]
pub fn browsers() -> Vec<(&'static str, bool)> {
    BROWSERS.iter().map(|&(name, program, _)| (name, crate::win::is_installed(program))).collect()
}

#[cfg(target_os = "macos")]
pub fn register() {
    register_where(|_| true);
}

/// A browser you opened for the first time after AudioFocus started.
/// On Windows nothing to do: the keys of all three browsers are written at the start.
pub fn register_new() {
    #[cfg(target_os = "macos")]
    register_where(|dir| !manifest_path(dir).exists());
}

#[cfg(target_os = "macos")]
fn register_where(wanted: impl Fn(&Path) -> bool) {
    match dirs::data_dir() {
        Some(data) => register_in(&data, wanted),
        None => log!("can't register bridge: no Application Support folder"),
    }
}

#[cfg(target_os = "macos")]
fn register_in(data: &Path, wanted: impl Fn(&Path) -> bool) {
    for (browser, _, dir) in BROWSERS {
        let dir = data.join(dir);
        let firefox = browser == "Firefox";
        // The others only if you opened them at least once: don't create their folders for them
        if (firefox || dir.is_dir()) && wanted(&dir) {
            let (key, extensions) =
                if firefox { ("allowed_extensions", &[EXTENSION_ID][..]) } else { ("allowed_origins", CHROMIUM_EXTENSIONS) };
            report(browser, write_manifest(&dir, key, extensions));
        }
    }
}

fn report(browser: &str, result: Result<PathBuf, String>) {
    match result {
        Ok(path) => log!("bridge registered for {browser}: {}", path.display()),
        Err(err) => log!("can't register bridge for {browser}: {err}"),
    }
}

fn manifest_path(browser_dir: &Path) -> PathBuf {
    browser_dir.join("NativeMessagingHosts").join(format!("{HOST_NAME}.json"))
}

/// `allowed_key` is how this browser calls the list of extensions that may use the bridge.
fn write_manifest(browser_dir: &Path, allowed_key: &str, extensions: &[&str]) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = manifest_path(browser_dir);
    std::fs::create_dir_all(path.parent().unwrap_or(browser_dir)).map_err(|e| e.to_string())?;
    let manifest = serde_json::json!({
        "name": HOST_NAME,
        "description": "AudioFocus bridge",
        "path": exe,
        "type": "stdio",
        allowed_key: extensions,
    });
    let data = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path)
}

/// On Windows each browser finds the file through a key of its own in the registry: (browser, program, key).
/// Chrome and Edge share a file, Firefox has its own, in our folder (%APPDATA%\AudioFocus).
#[cfg(windows)]
const BROWSERS: [(&str, &str, &str); 3] = [
    ("Firefox", "firefox.exe", r"Software\Mozilla\NativeMessagingHosts\audiofocus"),
    ("Google Chrome", "chrome.exe", r"Software\Google\Chrome\NativeMessagingHosts\audiofocus"),
    ("Microsoft Edge", "msedge.exe", r"Software\Microsoft\Edge\NativeMessagingHosts\audiofocus"),
];

/// Also for browsers you don't have yet: install one later and it works at once. The uninstaller
/// removes the keys (windows/hooks.nsh).
#[cfg(windows)]
pub fn register() {
    let hosts = crate::settings::settings_path().join("NativeMessagingHosts");
    let firefox = write_manifest(&hosts.join("Firefox"), "allowed_extensions", &[EXTENSION_ID]);
    let chromium = write_manifest(&hosts.join("Chromium"), "allowed_origins", CHROMIUM_EXTENSIONS);
    for (browser, _, key) in BROWSERS {
        let file = if browser == "Firefox" { &firefox } else { &chromium };
        report(browser, file.clone().and_then(|path| point_key_at(key, &path).map(|()| path)));
    }
}

/// The key's default value is where the file is. Creates the key if it isn't there (e.g. you deleted it).
#[cfg(windows)]
fn point_key_at(key: &str, file: &Path) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    let name = HSTRING::from(key);
    crate::win::write_text(PCWSTR(name.as_ptr()), PCWSTR::null(), file.as_os_str()).map_err(|e| format!("registry key {key}: {e}"))
}

#[cfg(all(test, any(target_os = "macos", windows)))]
mod tests {
    use super::*;

    #[test]
    fn old_extension_id_is_replaced() {
        let dir = std::env::temp_dir().join(format!("audiofocus-native-host-{}", std::process::id()));
        let path = manifest_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"name":"audiofocus","allowed_extensions":["old-id@audiofocus"]}"#).unwrap();

        assert_eq!(write_manifest(&dir, "allowed_extensions", &[EXTENSION_ID]), Ok(path.clone()));

        let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["allowed_extensions"], serde_json::json!(["extension@audiofocus.tinaz.space"]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn chrome_edge_and_arc_accept_the_extension_of_every_store() {
        let data = std::env::temp_dir().join(format!("audiofocus-stores-{}", std::process::id()));
        for (_, _, dir) in BROWSERS {
            std::fs::create_dir_all(data.join(dir)).unwrap();
        }

        register_in(&data, |_| true);

        for (browser, _, dir) in BROWSERS {
            let written = std::fs::read_to_string(manifest_path(&data.join(dir))).unwrap();
            let written: serde_json::Value = serde_json::from_str(&written).unwrap();
            if browser == "Firefox" {
                assert_eq!(written["allowed_extensions"], serde_json::json!(["extension@audiofocus.tinaz.space"]));
                assert!(written.get("allowed_origins").is_none());
            } else {
                assert_eq!(written["allowed_origins"], serde_json::json!([
                    "chrome-extension://fgigmndllofknjnbjkjjgkiogboibnnd/",
                    "chrome-extension://ehdolakgddfegbkplblemahkmgdfapkh/",
                    "chrome-extension://jgleneipefeofljhhomadooabhlipmlf/",
                ]), "{browser}");
            }
        }
        std::fs::remove_dir_all(&data).unwrap();
    }
}
