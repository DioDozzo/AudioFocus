// Some of it is only for the Mac, and isn't used on Windows
#![cfg_attr(windows, allow(dead_code))]

macro_rules! log {
    ($($arg:tt)*) => {{
        let line = format!("[AudioFocus] {} {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), format!($($arg)*));
        crate::log_file::line(&line);
        println!("{line}");
    }};
}
#[cfg(target_os = "macos")]
mod alert_volume;
#[cfg(target_os = "macos")]
mod applescript;
#[cfg(target_os = "macos")]
mod consent;
mod apps;
#[cfg(windows)]
mod audio_sessions;
pub mod bridge;
#[cfg_attr(windows, path = "devices_windows.rs")]
mod devices;
mod events;
mod feedback;
mod films;
#[cfg(any(windows, test))]
mod glyph;
mod grace;
#[cfg(windows)]
#[path = "installed_windows.rs"]
mod installed;
#[cfg(any(windows, test))]
mod installed_rules;
mod ipc;
mod log_file;
#[cfg(any(windows, test))]
#[path = "login_windows.rs"]
mod login;
#[cfg(any(windows, test))]
mod media_rules;
#[cfg(windows)]
#[path = "media_windows.rs"]
mod media;
mod music;
mod native_host;
#[cfg(any(windows, test))]
mod panel;
mod pausing;
#[cfg(windows)]
#[path = "programs_windows.rs"]
mod programs;
mod settings;
mod sound_sources;
mod state;
mod ui;
mod update;
#[cfg_attr(windows, path = "volume_windows.rs")]
mod volume;
#[cfg(target_os = "macos")]
mod volume_menu;
#[cfg(any(windows, test))]
mod volume_rules;
#[cfg(windows)]
mod win;
use ipc::already_running;
use state::Hub;
use std::sync::{Arc, Mutex};
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    log_file::start();
    let shared = Arc::new(Mutex::new(settings::initial_state()));
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            ui::get_view,
            ui::set_option,
            ui::set_app_enabled,
            ui::audio_apps,
            ui::app_symbol,
            ui::add_app,
            ui::remove_app,
            ui::audio_devices,
            ui::mixer_apps,
            ui::window_open,
            ui::set_app_volume,
            ui::trackpad_on_slider,
            ui::set_audio_device,
            ui::set_transparency,
            ui::get_extension,
            ui::open_automation_settings,
            ui::start_update,
            ui::open_download_page,
            ui::open_code_page,
            feedback::send_feedback,
            feedback::open_privacy_page,
            feedback::show_log,
            #[cfg(windows)]
            panel::panel_view,
            #[cfg(windows)]
            panel::panel_fit,
            #[cfg(windows)]
            panel::panel_close,
        ])
        .on_window_event(ui::on_window_event)
        .setup(move |app| {
            if already_running() {
                log!("another AudioFocus is already running");
                let handle = app.handle().clone();
                app.dialog()
                    .message("AudioFocus is already running.")
                    .title("AudioFocus")
                    .kind(MessageDialogKind::Warning)
                    .show(move |_| handle.exit(1));
                return Ok(());
            }
            native_host::register();
            #[cfg(windows)]
            {
                login::keep(shared.lock().unwrap().open_at_login);
                installed::start();
            }
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            #[cfg(target_os = "macos")]
            ui::watch_trackpad();
            #[cfg(target_os = "macos")]
            ui::allow_glass(app.handle());

            let hub = Hub {
                ui: app.handle().clone(),
                browsers: Default::default(),
                state: Arc::clone(&shared),
                music: Default::default(),
                grace_id: Default::default(),
                nothing_to_resume: Default::default(),
                clients: Default::default(),
            };
            app.manage(hub.clone());
            ui::build_tray(app, &hub)?;
            update::watch(hub.clone());
            let two_columns = hub.state.lock().unwrap().two_columns;
            if two_columns || cfg!(windows) {
                ui::fit_window(app.handle(), two_columns);
            }
            ui::color_window(app.handle());
            #[cfg(windows)]
            {
                ui::follow_taskbar(app.handle());
                panel::init(app.handle());
            }
            // The first time, show what AudioFocus does: an icon in the menu bar is easy to miss
            let first_start = settings::first_start();
            if first_start {
                settings::save_state(&hub.state.lock().unwrap());
            }
            // After an update, show that it's open again, with the new version
            if update::just_updated() || first_start {
                ui::show_settings(app.handle());
            }
            #[cfg(target_os = "macos")]
            {
                let window = hub.clone();
                consent::on_change(move || window.changed());
                let allowed = hub.state.lock().unwrap().audio_allowed_for.clone();
                let remember = hub.clone();
                volume::allowed_before(allowed.as_deref(), move |build| {
                    let mut s = remember.state.lock().unwrap();
                    s.audio_allowed_for = build;
                    settings::save_state(&s);
                    drop(s);
                    remember.changed(); // the window explains the purple dot only while it's allowed
                });
                for v in hub.state.lock().unwrap().volumes.iter() {
                    volume::set(&v.id, v.volume);
                }
            }
            #[cfg(windows)]
            volume::start(hub.clone());
            // Two threads: the ears go on listening while this one waits for a slow osascript
            {
                let s = hub.state.lock().unwrap();
                sound_sources::configure(s.sound_sources(), s.enabled && s.resume_on_mute, s.pause_on_ring);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            sound_sources::start(tx);
            let decides = hub.clone();
            std::thread::spawn(move || {
                for heard in rx {
                    log!("from other app: {heard:?}");
                    match heard {
                        sound_sources::Heard::Started(source) => events::app_started(&source, false, &decides),
                        sound_sources::Heard::Rings(source) => events::app_started(&source, true, &decides),
                        sound_sources::Heard::Stopped(source, why) => events::app_stopped(&source, why, &decides),
                    }
                }
            });

            // One thread per music app: pausing or asking one (osascript) can take seconds
            music::listen();
            for &player in music::PLAYERS {
                let hub = hub.clone();
                let watcher = player.watch();
                std::thread::spawn(move || {
                    // None: nothing to compare with (first time, or switched off in the settings)
                    let mut was_playing = None;
                    loop {
                        if !hub.state.lock().unwrap().app_on(player.bundle_id()) {
                            was_playing = None;
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            continue;
                        }
                        let (playing, at) = if was_playing.is_none() { watcher.now() } else { watcher.next() };
                        if was_playing.is_some_and(|was| was != playing) {
                            events::music_changed(player, playing, at, &hub);
                        }
                        was_playing = Some(playing);
                    }
                });
            }

            std::thread::spawn(move || ipc::listen(hub));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
