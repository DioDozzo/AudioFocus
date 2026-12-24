// The volume of the system's own sounds and of the apps playing now, in the menu bar menu (the rows are in
// volume_menu.m). Also the right click on the icon, which turns AudioFocus on or off.
use crate::alert_volume;
use crate::state::Hub;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::OnceLock;
use tauri::tray::TrayIcon;

unsafe extern "C" {
    fn af_volume_menu_init(
        status_item: *const c_void,
        opening: extern "C" fn(),
        changed: extern "C" fn(*const c_char, *const c_char, f32, i32),
        right_clicked: extern "C" fn(),
    );
    fn af_volume_menu_show(apps: *const *const c_char, names: *const *const c_char, volumes: *const f32, count: i32, blocked: i32);
}

static HUB: OnceLock<Hub> = OnceLock::new();

pub fn init(tray: &TrayIcon, hub: &Hub) -> tauri::Result<()> {
    let _ = HUB.set(hub.clone());
    tray.with_inner_tray_icon(|tray| {
        if let Some(item) = tray.ns_status_item() {
            unsafe { af_volume_menu_init((&raw const *item).cast(), opening, changed, right_clicked) };
        }
    })
}

/// You opened the menu: show what we know at once, then ask macOS.
extern "C" fn opening() {
    refresh();
    std::thread::spawn(|| {
        if alert_volume::look() {
            refresh();
        }
    });
}

extern "C" fn right_clicked() {
    if let Some(hub) = HUB.get() {
        crate::ui::toggle_enabled(&hub.ui);
    }
}

/// Not on the main thread: looking an app up can take a moment the first time.
pub fn refresh() {
    std::thread::spawn(|| {
        let Some(hub) = HUB.get() else { return };
        let mut playing = crate::ui::apps_playing();
        playing.sort_by_key(|a| a.name.to_lowercase());
        let saved = hub.state.lock().unwrap().volumes.clone();
        let mut rows = vec![(alert_volume::ID.to_string(), "System".to_string(), alert_volume::known())];
        rows.extend(playing.into_iter().map(|app| {
            let volume = saved.iter().find(|v| v.id == app.id).map_or(1.0, |v| v.volume);
            (app.id, app.name, volume)
        }));
        let (mut ids, mut names, mut volumes) = (Vec::new(), Vec::new(), Vec::new());
        for (id, name, volume) in rows {
            let (Ok(id), Ok(name)) = (CString::new(id), CString::new(name)) else { continue };
            volumes.push(volume);
            ids.push(id);
            names.push(name);
        }
        let pointers = |list: &[CString]| list.iter().map(|s| s.as_ptr()).collect::<Vec<_>>();
        let blocked = crate::volume::not_allowed() as i32;
        unsafe { af_volume_menu_show(pointers(&ids).as_ptr(), pointers(&names).as_ptr(), volumes.as_ptr(), ids.len() as i32, blocked) };
    });
}

extern "C" fn changed(app: *const c_char, name: *const c_char, volume: f32, save: i32) {
    let Some(hub) = HUB.get() else { return };
    let text = |s: *const c_char| unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
    crate::ui::change_volume(hub, text(app), text(name), volume, save != 0);
    if save != 0 {
        hub.changed();
    }
}
