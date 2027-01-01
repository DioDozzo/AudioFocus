// Tells Firefox, Arc, Chrome, Edge, Brave, Vivaldi and Opera where the bridge is (the "native messaging host" file).
// Written at every start, so it always points at the app running now.
use std::path::{Path, PathBuf};

const HOST_NAME: &str = "audiofocus"; // must match connectNative("audiofocus") in background.js
// Must match the production ID in extension/manifest.json. Firefox Add-ons never takes back an ID once deleted.
const EXTENSION_ID: &str = "extension@audiofocus.tinaz.space";
const FIREFOX_EXTENSION_IDS: &[&str] = &[EXTENSION_ID, "audiofocus@local.dev"];

/// Arc/Chrome/Edge: every store gives the extension an id of its own, and the app takes all of them in every browser,
/// because you can also install it in Edge and Arc from the Chrome Web Store.
const CHROMIUM_EXTENSIONS: &[&str] = &[
    "chrome-extension://fgigmndllofknjnbjkjjgkiogboibnnd/", // "Load unpacked": it comes from "key" in manifest.json
    "chrome-extension://ehdolakgddfegbkplblemahkmgdfapkh/", // Edge Add-ons
    "chrome-extension://jgleneipefeofljhhomadooabhlipmlf/", // Chrome Web Store
];

/// The browsers the extension works in: the name of the program (as bridge.rs finds it), its bundle ID
/// and its folder.
#[cfg(target_os = "macos")]
const BROWSERS: [(&str, &str, &str); 7] = [
    ("Firefox", "org.mozilla.firefox", "Mozilla"),
    ("Google Chrome", "com.google.Chrome", "Google/Chrome"),
    ("Microsoft Edge", "com.microsoft.edgemac", "Microsoft Edge"),
    ("Arc", "company.thebrowser.Browser", "Arc/User Data"),
    ("Brave Browser", "com.brave.Browser", "BraveSoftware/Brave-Browser"),
    ("Vivaldi", "com.vivaldi.Vivaldi", "Vivaldi"),
    ("Opera", "com.operasoftware.Opera", "com.operasoftware.Opera"),
];
/// The first ones are in the settings even if you don't have them, with a button to get the extension. The others only
/// if you have them: we don't suggest every browser there is
#[cfg(target_os = "macos")]
const SUGGESTED: usize = 4;

/// Opera's own help says it looks in Chrome's folder: we write there too, even without Chrome
#[cfg(target_os = "macos")]
const OPERA_ALSO: &str = "Google/Chrome";

/// All of them, and if they are on this computer.
#[cfg(target_os = "macos")]
pub fn browsers() -> Vec<(&'static str, bool)> {
    unsafe extern "C" {
        fn af_is_installed(bundle_id: *const std::ffi::c_char) -> i32;
    }
    let installed = |id: &str| std::ffi::CString::new(id).is_ok_and(|id| unsafe { af_is_installed(id.as_ptr()) } == 1);
    shown(BROWSERS.iter().map(|&(name, id, _)| (name, installed(id))), SUGGESTED)
}

#[cfg(windows)]
pub fn browsers() -> Vec<(&'static str, bool)> {
    shown(BROWSERS.iter().map(|&(name, program, _)| (name, crate::win::is_installed(program))), SUGGESTED)
}

#[cfg(any(target_os = "macos", windows))]
fn shown(browsers: impl Iterator<Item = (&'static str, bool)>, suggested: usize) -> Vec<(&'static str, bool)> {
    browsers.enumerate().filter(|&(i, (_, installed))| i < suggested || installed).map(|(_, browser)| browser).collect()
}

/// The store where a browser gets our extension: its name and our page there. None for the browsers we have no
/// page for.
pub fn store(browser: &str) -> Option<(&'static str, &'static str)> {
    Some(match browser {
        "Firefox" => ("Firefox Add-ons", "https://addons.mozilla.org/firefox/addon/audiofocus/"),
        "Microsoft Edge" => (
            "Microsoft Edge Add-ons",
            "https://microsoftedge.microsoft.com/addons/detail/audiofocus/ehdolakgddfegbkplblemahkmgdfapkh",
        ),
        "Google Chrome" | "Arc" => (
            "the Chrome Web Store",
            "https://chromewebstore.google.com/detail/audiofocus/jgleneipefeofljhhomadooabhlipmlf",
        ),
        _ => return None,
    })
}

/// Opens a page in this browser, also if you use another one: an extension is installed only from its own.
/// False if you don't have it or it didn't open. Can take a moment.
pub fn open_in(browser: &str, page: &str) -> bool {
    let Some((name, program, _)) = BROWSERS.iter().find(|(name, _, _)| *name == browser) else { return false };
    // Windows shows an error of its own for a program that isn't there
    if !browsers().contains(&(*name, true)) {
        return false;
    }
    #[cfg(windows)]
    return crate::win::open_with(program, page);
    #[cfg(not(windows))]
    std::process::Command::new("open").args(["-b", program, page]).status().is_ok_and(|status| status.success())
}

#[cfg(target_os = "macos")]
pub fn register() {
    register_where(|_| true);
}

/// A browser you opened for the first time after AudioFocus started.
/// On Windows nothing to do: the keys of all the browsers are written at the start.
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
                if firefox { ("allowed_extensions", FIREFOX_EXTENSION_IDS) } else { ("allowed_origins", CHROMIUM_EXTENSIONS) };
            report(browser, write_manifest(&dir, key, extensions));
            if browser == "Opera" && wanted(&data.join(OPERA_ALSO)) {
                report(browser, write_manifest(&data.join(OPERA_ALSO), key, extensions));
            }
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

/// On Windows each browser finds the file through a key in the registry: (browser, program, key).
/// All but Firefox share a file, Firefox has its own, in our folder (%APPDATA%\AudioFocus).
#[cfg(windows)]
const BROWSERS: [(&str, &str, &str); 6] = [
    ("Firefox", "firefox.exe", r"Software\Mozilla\NativeMessagingHosts\audiofocus"),
    ("Google Chrome", "chrome.exe", r"Software\Google\Chrome\NativeMessagingHosts\audiofocus"),
    ("Microsoft Edge", "msedge.exe", r"Software\Microsoft\Edge\NativeMessagingHosts\audiofocus"),
    ("Brave", "brave.exe", r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\audiofocus"),
    ("Vivaldi", "vivaldi.exe", r"Software\Vivaldi\NativeMessagingHosts\audiofocus"),
    ("Opera", "opera.exe", r"Software\Google\Chrome\NativeMessagingHosts\audiofocus"), // Opera reads Chrome's key
];
#[cfg(windows)]
const SUGGESTED: usize = 3;
/// Brave and Vivaldi look here and in Chrome's key, not always in their own (Chromium's launch_context_win.cc)
#[cfg(windows)]
const CHROMIUM_KEY: &str = r"Software\Chromium\NativeMessagingHosts\audiofocus";

/// Also for browsers you don't have yet: install one later and it works at once. The uninstaller
/// removes the keys (windows/hooks.nsh).
#[cfg(windows)]
pub fn register() {
    let hosts = crate::settings::settings_path().join("NativeMessagingHosts");
    let firefox = write_manifest(&hosts.join("Firefox"), "allowed_extensions", FIREFOX_EXTENSION_IDS);
    let chromium = write_manifest(&hosts.join("Chromium"), "allowed_origins", CHROMIUM_EXTENSIONS);
    for (browser, _, key) in BROWSERS {
        let file = if browser == "Firefox" { &firefox } else { &chromium };
        report(browser, file.clone().and_then(|path| point_key_at(key, &path).map(|()| path)));
    }
    report("Chromium", chromium.clone().and_then(|path| point_key_at(CHROMIUM_KEY, &path).map(|()| path)));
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
    fn extension_ids_are_replaced_with_production_and_local_ids() {
        let dir = std::env::temp_dir().join(format!("audiofocus-native-host-{}", std::process::id()));
        let path = manifest_path(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"name":"audiofocus","allowed_extensions":["old-id@audiofocus"]}"#).unwrap();

        assert_eq!(write_manifest(&dir, "allowed_extensions", FIREFOX_EXTENSION_IDS), Ok(path.clone()));

        let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            written["allowed_extensions"],
            serde_json::json!(["extension@audiofocus.tinaz.space", "audiofocus@local.dev"])
        );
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
                assert_eq!(
                    written["allowed_extensions"],
                    serde_json::json!(["extension@audiofocus.tinaz.space", "audiofocus@local.dev"])
                );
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

    #[cfg(target_os = "macos")]
    #[test]
    fn opera_finds_the_bridge_also_without_chrome() {
        let data = std::env::temp_dir().join(format!("audiofocus-opera-{}", std::process::id()));
        std::fs::create_dir_all(data.join("com.operasoftware.Opera")).unwrap();

        register_in(&data, |_| true);

        assert!(manifest_path(&data.join("com.operasoftware.Opera")).exists());
        assert!(manifest_path(&data.join("Google/Chrome")).exists(), "Opera's help says it looks in Chrome's folder");
        assert!(!data.join("BraveSoftware").exists(), "no folder for a browser you never opened");
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn every_button_opens_the_store_of_its_browser() {
        let site = |browser: &str| match browser {
            "Firefox" => Some("https://addons.mozilla.org/"),
            "Microsoft Edge" => Some("https://microsoftedge.microsoft.com/"),
            "Google Chrome" | "Arc" => Some("https://chromewebstore.google.com/"),
            _ => None, // no store of its own: no button
        };
        for (browser, _, _) in BROWSERS {
            assert_eq!(store(browser).is_some(), site(browser).is_some(), "{browser}");
            if let (Some((_, page)), Some(site)) = (store(browser), site(browser)) {
                assert!(page.starts_with(site), "{browser}: {page}");
            }
        }
        // The browsers in the settings also when you don't have them: all with a button
        assert!(BROWSERS[..SUGGESTED].iter().all(|(browser, _, _)| store(browser).is_some()));
    }

    #[test]
    fn the_extension_of_a_store_page_is_one_the_app_accepts() {
        for browser in ["Google Chrome", "Microsoft Edge", "Arc"] {
            let (_, page) = store(browser).unwrap();
            let id = page.rsplit('/').next().unwrap();
            assert!(CHROMIUM_EXTENSIONS.contains(&format!("chrome-extension://{id}/").as_str()), "{browser}: {id}");
        }
    }

    #[test]
    fn a_browser_without_a_store_opens_nothing() {
        for name in ["Brave", "Netscape", ""] {
            assert!(tauri::async_runtime::block_on(crate::ui::get_extension(name.into())).is_err(), "{name:?}");
        }
    }

    #[test]
    fn the_settings_suggest_only_the_first_browsers() {
        let all = [("Firefox", false), ("Google Chrome", true), ("Brave", false), ("Vivaldi", true)].into_iter();
        assert_eq!(shown(all, 2), [("Firefox", false), ("Google Chrome", true), ("Vivaldi", true)]);
    }
}
