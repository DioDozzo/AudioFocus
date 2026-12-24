use crate::apps::{self, Role};
use crate::state::{AppState, DelayFeel, Theme};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(serde::Serialize, serde::Deserialize)]
pub struct SavedSettings {
    pub enabled: bool,
    pub resume_after_pause: String,
    pub after_video_ends: String,
    pub resume_on_mute: bool,
    #[serde(default = "default_true")]
    pub resume_media: bool,
    #[serde(default = "default_true")]
    pub pause_on_ring: bool,
    #[serde(default)] // off
    pub fade_in: bool,
    #[serde(default = "default_forget_after")]
    pub forget_after: u16,
    #[serde(default = "default_true")]
    pub resume_previous_music: bool,
    #[serde(default)] // off
    pub two_columns: bool,
    #[serde(default)]
    pub theme: String,
    #[serde(default = "default_transparency", rename = "window_transparency")]
    pub transparency: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_size: Option<u8>,
    /// Bundle IDs of the apps you switched off
    #[serde(default)]
    pub disabled_apps: Vec<String>,
    #[serde(default)]
    pub added_apps: Vec<AddedApp>,
    /// Built-in apps you removed
    #[serde(default)]
    pub removed_apps: Vec<String>,
    /// See `AppState::extensions`
    #[serde(default)]
    pub extensions: std::collections::BTreeMap<String, String>,
    /// On macOS those at 100% aren't saved. On Windows they are, if you chose it: see volume_rules.rs
    #[serde(default)]
    pub volumes: Vec<AppVolume>,
    /// See `AppState::open_at_login`
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open_at_login: bool,
    /// See `AppState::audio_allowed_for`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_allowed_for: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AppVolume {
    pub id: String,
    pub name: String,
    /// 0...1
    pub volume: f32,
    /// Windows only: the outputs where Windows has this volume too, by their ID
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AddedApp {
    pub id: String,
    pub name: String,
    pub role: Role,
}
fn default_transparency() -> u8 {
    50 // the theme as designed
}

fn default_forget_after() -> u16 {
    30
}

fn default_true() -> bool {
    true
}

pub fn settings_path() -> PathBuf {
    let mut dir = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    dir.push("AudioFocus");
    dir
}

fn load(dir: &Path) -> Option<SavedSettings> {
    let path = dir.join("settings.json");
    let read = match fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None, // the first time
        Err(e) => Err(e.to_string()),
        Ok(data) => serde_json::from_str(&data).map_err(|e| e.to_string()),
    };
    read.inspect_err(|e| {
        // The next change writes new settings over them
        let copy = dir.join("settings-unreadable.json");
        let kept = fs::copy(&path, &copy).map_or_else(|e| format!("can't copy them: {e}"), |_| format!("kept in {}", copy.display()));
        log!("the settings can't be read, starting from new ones: {e} ({kept})");
    })
    .ok()
}

fn save(dir: &Path, settings: &SavedSettings) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join("settings.json");
    let data = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    // Written apart and then swapped: a crash halfway leaves the old ones whole
    let new = dir.join("settings.json.new");
    let written = fs::File::create(&new).and_then(|mut file| {
        file.write_all(data.as_bytes())?;
        file.sync_all()
    });
    written.and_then(|_| fs::rename(&new, path)).map_err(|e| e.to_string())
}

static FIRST_START: AtomicBool = AtomicBool::new(false);

/// Nobody has ever used AudioFocus on this computer before now.
pub fn first_start() -> bool {
    FIRST_START.load(Ordering::SeqCst)
}

pub fn initial_state() -> AppState {
    FIRST_START.store(!settings_path().join("settings.json").exists(), Ordering::SeqCst);
    let saved = load(&settings_path());
    let s = saved.as_ref();
    AppState {
        enabled: s.map(|s| s.enabled).unwrap_or(true),
        paused: None,
        paused_at: std::time::SystemTime::now(),
        ring: None,
        films_paused: Default::default(),
        pausing: Default::default(),
        music_started: None,
        video_under_music: None,
        last_hold: 0,
        commands: Default::default(),
        resume_after_pause: s.map(|s| feel_from_label(&s.resume_after_pause)).unwrap_or(DelayFeel::Short),
        after_video_ends: s.map(|s| feel_from_label(&s.after_video_ends)).unwrap_or(DelayFeel::Long),
        resume_on_mute: s.map(|s| s.resume_on_mute).unwrap_or(true),
        resume_media: s.map(|s| s.resume_media).unwrap_or(true),
        pause_on_ring: s.map(|s| s.pause_on_ring).unwrap_or(true),
        fade_in: s.map(|s| s.fade_in).unwrap_or(false),
        forget_after: s.map_or_else(default_forget_after, |s| s.forget_after),
        resume_previous_music: s.map(|s| s.resume_previous_music).unwrap_or(true),
        two_columns: s.map(|s| s.two_columns).unwrap_or(false),
        theme: Theme::from_label(s.map_or("", |s| &s.theme)),
        transparency: s.map_or_else(default_transparency, |s| s.transparency),
        text_size: s.and_then(|s| s.text_size),
        apps: apps::all(
            s.map(|s| s.disabled_apps.as_slice()).unwrap_or_default(),
            s.map(|s| s.added_apps.as_slice()).unwrap_or_default(),
            s.map(|s| s.removed_apps.as_slice()).unwrap_or_default(),
        ),
        extensions: s.map(|s| s.extensions.clone()).unwrap_or_default(),
        volumes: s.map(|s| s.volumes.clone()).unwrap_or_default(),
        open_at_login: s.is_some_and(|s| s.open_at_login),
        audio_allowed_for: s.and_then(|s| s.audio_allowed_for.clone()),
        playing: Default::default(),
    }
}

pub fn save_state(state: &AppState) {
    let settings = SavedSettings {
        enabled: state.enabled,
        resume_after_pause: state.resume_after_pause.label().to_string(),
        after_video_ends: state.after_video_ends.label().to_string(),
        resume_on_mute: state.resume_on_mute,
        resume_media: state.resume_media,
        pause_on_ring: state.pause_on_ring,
        fade_in: state.fade_in,
        forget_after: state.forget_after,
        resume_previous_music: state.resume_previous_music,
        two_columns: state.two_columns,
        theme: state.theme.label().to_string(),
        transparency: state.transparency,
        text_size: state.text_size,
        disabled_apps: state.apps.iter().filter(|a| !a.enabled).map(|a| a.id.clone()).collect(),
        added_apps: state
            .apps
            .iter()
            .filter(|a| a.added)
            .map(|a| AddedApp { id: a.id.clone(), name: a.name.clone(), role: a.role })
            .collect(),
        removed_apps: apps::removed_built_ins(&state.apps),
        extensions: state.extensions.clone(),
        volumes: state.volumes.clone(),
        open_at_login: state.open_at_login,
        audio_allowed_for: state.audio_allowed_for.clone(),
    };
    if let Err(e) = save(&settings_path(), &settings) {
        log!("save failed: {e}");
    }
}

pub fn feel_from_label(s: &str) -> DelayFeel {
    match s {
        "Instant" => DelayFeel::Instant,
        "Medium" => DelayFeel::Medium,
        "Long" => DelayFeel::Long,
        _ => DelayFeel::Short,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVED: &str = r#"{"enabled":false,"resume_after_pause":"Medium","after_video_ends":"Long","resume_on_mute":true}"#;

    /// A folder of its own for a test, empty.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("audiofocus-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn settings_that_cannot_be_read_are_kept_aside() {
        let dir = folder("unreadable");
        assert!(load(&dir).is_none());
        assert!(!dir.join("settings-unreadable.json").exists(), "there were none");
        for broken in [&SAVED.as_bytes()[..40], &[0xff, 0xfe, 0x00]] {
            fs::write(dir.join("settings.json"), broken).unwrap();
            assert!(load(&dir).is_none());
            assert_eq!(fs::read(dir.join("settings-unreadable.json")).unwrap(), broken);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// Whoever reads the file while it's written, or after a crash halfway, must find whole settings: the old
    /// ones or the new ones. An open file shows whether it was written over or swapped.
    #[test]
    fn new_settings_take_the_place_of_the_old_ones_all_at_once() {
        use std::io::Read;
        let dir = folder("swap");
        fs::write(dir.join("settings.json"), SAVED).unwrap();
        let mut old = fs::File::open(dir.join("settings.json")).unwrap();
        let mut settings = load(&dir).unwrap();
        settings.enabled = true;
        save(&dir, &settings).unwrap();
        let mut text = String::new();
        old.read_to_string(&mut text).unwrap();
        assert_eq!(text, SAVED);
        assert!(load(&dir).unwrap().enabled);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing left over");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_call_that_rings_pauses_the_music_until_you_switch_it_off() {
        let older: SavedSettings = serde_json::from_str(SAVED).unwrap();
        assert!(older.pause_on_ring);
        let off = SavedSettings { pause_on_ring: false, ..older };
        assert!(!serde_json::from_str::<SavedSettings>(&serde_json::to_string(&off).unwrap()).unwrap().pause_on_ring);
    }

    #[test]
    fn the_audio_permission_counts_as_never_seen_in_older_settings() {
        // They only said yes or no: not which build got it
        let old = SAVED.replace('}', r#","audio_allowed":true}"#);
        let saved: SavedSettings = serde_json::from_str(&old).unwrap();
        assert_eq!(saved.audio_allowed_for, None);
        let new = SavedSettings { audio_allowed_for: Some("this build".into()), ..saved };
        let again: SavedSettings = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(again.audio_allowed_for.as_deref(), Some("this build"));
    }
}
