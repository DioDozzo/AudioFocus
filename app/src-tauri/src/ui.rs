// The menu bar icon and the settings window. Both change the same settings: after every change
// `changed` saves them, updates the menu and the ears, and tells the window.
use crate::apps::{AppEntry, Candidate, Role};
use crate::settings::{self, feel_from_label};
use crate::state::{Browser, DelayFeel, Hub, Theme};
use serde::Serialize;
use serde_json::Value;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, IconMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent, Wry};

/// The text sizes you can have in the settings window: 12, 13, 14 and 15 points, as percent of the
/// 13 of macOS. The same as in main.ts
const TEXT_SIZES: [u8; 4] = [92, 100, 108, 115];

fn nearest_text_size(percent: u8) -> u8 {
    TEXT_SIZES.into_iter().min_by_key(|size| size.abs_diff(percent)).unwrap_or(100)
}

/// The text size you chose. None if it is the one of the computer: the window goes on following that.
fn your_text_size(chosen: Option<u8>, computer: u8) -> Option<u8> {
    chosen.map(nearest_text_size).filter(|&size| size != nearest_text_size(computer))
}

/// The text size for a text size category of macOS, in percent.
fn text_size_of(category: &str) -> u8 {
    match category.trim_start_matches("UICTContentSizeCategory") {
        "XXXS" | "XXS" => 85,
        "XS" => 90,
        "S" => 95,
        "M" => 110,
        "L" => 115,
        "XL" => 120,
        "XXL" => 125,
        "XXXL" => 130,
        c if c.starts_with("AX") || c.starts_with("Accessibility") => 135,
        _ => 100, // "DEFAULT", or a name we don't know
    }
}

#[cfg(target_os = "macos")]
fn system_text_size() -> u8 {
    unsafe extern "C" {
        fn af_text_size_category(out: *mut std::ffi::c_char, size: i32);
    }
    let mut out = [0 as std::ffi::c_char; 64];
    unsafe {
        af_text_size_category(out.as_mut_ptr(), out.len() as i32);
        text_size_of(&std::ffi::CStr::from_ptr(out.as_ptr()).to_string_lossy())
    }
}

/// The web view of Windows already makes the whole page bigger with "Make text bigger", by itself (measured on
/// Windows 10): the size of the computer is our 100%, whatever it is.
#[cfg(not(target_os = "macos"))]
fn system_text_size() -> u8 {
    100
}

#[cfg(test)]
mod text_size_tests {
    #[test]
    fn follows_the_category_of_macos() {
        assert_eq!(super::text_size_of("DEFAULT"), 100);
        assert_eq!(super::text_size_of(""), 100);
        assert_eq!(super::text_size_of("XL"), 120);
        assert_eq!(super::nearest_text_size(super::text_size_of("AX3")), 115);
        assert_eq!(super::nearest_text_size(super::text_size_of("XS")), 92);
    }

    #[test]
    fn back_to_the_size_of_the_computer_is_not_a_choice() {
        assert_eq!(super::your_text_size(None, 100), None);
        assert_eq!(super::your_text_size(Some(108), 100), Some(108));
        assert_eq!(super::your_text_size(Some(100), 100), None);
        assert_eq!(super::your_text_size(Some(115), 135), None, "the computer's is bigger than our biggest");
    }
}

const RESUME_FEELS: [DelayFeel; 4] = [DelayFeel::Instant, DelayFeel::Short, DelayFeel::Medium, DelayFeel::Long];
const ENDS_FEELS: [DelayFeel; 3] = [DelayFeel::Instant, DelayFeel::Short, DelayFeel::Long];

/// What we change in the menu when a setting changes.
struct MenuItems {
    enabled: CheckMenuItem<Wry>,
    resume_media: CheckMenuItem<Wry>,
    icon_on: Image<'static>,
    /// The same in black, for a light taskbar
    #[cfg(windows)]
    icon_on_light: Image<'static>,
    icon_off: Image<'static>,
    menu: Menu<Wry>,
    /// Only in the menu while there is an update
    update: IconMenuItem<Wry>,
}

impl MenuItems {
    fn icon(&self, enabled: bool) -> Image<'static> {
        #[cfg(windows)]
        if enabled && crate::win::taskbar_is_light() {
            return self.icon_on_light.clone();
        }
        if enabled { self.icon_on.clone() } else { self.icon_off.clone() }
    }
}

#[cfg(windows)]
fn in_black(image: &Image) -> Image<'static> {
    let pixels = image.rgba().chunks_exact(4).flat_map(|pixel| [0, 0, 0, pixel[3]]).collect();
    Image::new_owned(pixels, image.width(), image.height())
}

/// Our icon near the clock. We don't keep it: Tauri takes it away when it lets go of it as AudioFocus quits, and with
/// a copy of ours still around it would stay there until you move the pointer over it.
#[cfg(windows)]
fn tray(app: &AppHandle) -> Option<TrayIcon> {
    app.tray_by_id("main")
}

/// The icon stays visible when you make the taskbar light or dark.
#[cfg(windows)]
pub fn follow_taskbar(app: &AppHandle) {
    let app = app.clone();
    crate::win::watch_colors(move || {
        let enabled = app.state::<Hub>().state.lock().unwrap().enabled;
        if let Some(tray) = tray(&app) {
            let _ = tray.set_icon(Some(app.state::<MenuItems>().icon(enabled)));
        }
    });
}

pub fn build_tray(app: &tauri::App, hub: &Hub) -> tauri::Result<()> {
    let (enabled, resume_media) = {
        let s = hub.state.lock().unwrap();
        (s.enabled, s.resume_media)
    };
    // With AudioFocus off "Resume media" does nothing, so it's grey, like in the window
    let resume_media = CheckMenuItem::with_id(app, "resume-media", "Resume media", enabled, resume_media, None::<&str>)?;
    let enabled = CheckMenuItem::with_id(app, "enabled", "Enabled", true, enabled, None::<&str>)?;
    // On Windows the keys of this menu work only while it is open: better not to show them
    let keys = if cfg!(target_os = "macos") { Some("CmdOrCtrl+,") } else { None };
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, keys)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &enabled,
            &resume_media,
            &PredefinedMenuItem::separator(app)?,
            &settings,
            &quit,
        ],
    )?;

    let update = IconMenuItem::with_id(app, "update", "Update", true, Some(update_dot()), None::<&str>)?;
    let icon_on = Image::from_bytes(include_bytes!("../icons/audiofocus-icon.png"))?;
    let items = MenuItems {
        menu: menu.clone(),
        update,
        enabled,
        resume_media,
        #[cfg(windows)]
        icon_on_light: in_black(&icon_on),
        icon_on,
        icon_off: Image::from_bytes(include_bytes!("../icons/audiofocus-icon-grey.png"))?,
    };
    let tray = TrayIconBuilder::with_id("main")
        .icon(items.icon(hub.state.lock().unwrap().enabled))
        .icon_as_template(true) // macOS draws it black or white, like the icons next to it
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| on_menu(app, event.id.as_ref()));
    #[cfg(windows)]
    let tray = tray.tooltip("AudioFocus").show_menu_on_left_click(false).on_tray_icon_event(|tray, event| crate::panel::on_icon(tray.app_handle(), event));
    let tray = tray.build(app)?;
    #[cfg(target_os = "macos")]
    {
        crate::volume_menu::init(&tray, hub)?;
        app.manage(tray);
    }
    #[cfg(windows)]
    drop(tray);
    app.manage(items);
    Ok(())
}

/// The orange dot next to "Update to 0.9.1".
fn update_dot() -> Image<'static> {
    const SIDE: u32 = 32;
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let from_middle = (f64::from(x) - 15.5).hypot(f64::from(y) - 15.5);
            let alpha = ((7.5 - from_middle).clamp(0.0, 1.0) * 255.0) as u8;
            pixels.extend([0xff, 0x6b, 0x2c, alpha]);
        }
    }
    Image::new_owned(pixels, SIDE, SIDE)
}

/// Puts "Update to 0.9.1" in the menu bar menu, under the first line, or takes it out. While it updates the
/// line says how far it is, and you can't press it.
pub fn show_update(app: &AppHandle) {
    let items = app.state::<MenuItems>();
    let update = crate::update::view();
    if let Some(update) = &update {
        let _ = items.update.set_text(update.line());
        let _ = items.update.set_enabled(!update.updating);
    }
    let there = items.menu.get("update").is_some();
    let result = match (update.is_some(), there) {
        (true, false) => items.menu.insert(&items.update, 3),
        (false, true) => items.menu.remove(&items.update),
        _ => Ok(()),
    };
    if let Err(e) = result {
        log!("update in the menu: {e}");
    }
}

#[tauri::command]
pub fn start_update(app: AppHandle) {
    crate::update::start(&app);
}

/// To download the new version by hand, when AudioFocus couldn't.
#[tauri::command]
pub fn open_download_page() {
    crate::update::open_page();
}

/// Where anyone can read the code: the GPL wants whoever has the app to be able to find it.
const CODE_PAGE: &str = "https://github.com/DioDozzo/AudioFocus";

#[tauri::command]
pub fn open_code_page() -> Result<(), String> {
    open_page(CODE_PAGE)
}

pub fn on_menu(app: &AppHandle, id: &str) {
    let items = app.state::<MenuItems>();
    let result = match id {
        "quit" => {
            #[cfg(windows)]
            crate::volume::before_closing();
            return app.exit(0);
        }
        "settings" => return show_settings(app),
        "update" => return crate::update::start(app),
        "enabled" => apply(app, "enabled", &Value::Bool(items.enabled.is_checked().unwrap_or(true))),
        "resume-media" => apply(app, "resume_media", &Value::Bool(items.resume_media.is_checked().unwrap_or(true))),
        _ => Ok(()),
    };
    if let Err(e) = result {
        log!("menu: {e}");
    }
}

/// The same as "Enabled" in the menu. On Windows a right click opens the menu, as everywhere there.
#[cfg(target_os = "macos")]
pub fn toggle_enabled(app: &AppHandle) {
    let enabled = app.state::<Hub>().state.lock().unwrap().enabled;
    if let Err(e) = apply(app, "enabled", &Value::Bool(!enabled)) {
        log!("right click: {e}");
    }
}

fn apply(app: &AppHandle, name: &str, value: &Value) -> Result<(), String> {
    let hub = app.state::<Hub>();
    {
        let mut s = hub.state.lock().unwrap();
        let on = || value.as_bool().ok_or(format!("{name}: expected true or false"));
        let feel = || value.as_str().map(feel_from_label).ok_or(format!("{name}: expected a delay"));
        match name {
            "enabled" => {
                s.enabled = on()?;
                if !s.enabled {
                    s.paused = None; // nothing to resume by surprise later
                    s.video_under_music = None;
                }
            }
            "resume_media" => s.resume_media = on()?,
            "pause_on_ring" => s.pause_on_ring = on()?,
            "fade_in" => s.fade_in = on()?,
            "forget_after" => {
                s.forget_after = match value.as_u64() {
                    Some(minutes @ (0 | 15 | 30 | 60)) => minutes as u16,
                    _ => return Err(format!("{name}: expected 0, 15, 30 or 60 minutes")),
                }
            }
            "resume_on_mute" => s.resume_on_mute = on()?,
            "resume_previous_music" => s.resume_previous_music = on()?,
            "two_columns" => s.two_columns = on()?,
            // At the size of the computer the window follows it again
            "text_size" => s.text_size = your_text_size(value.as_u64().map(|v| v.min(255) as u8), system_text_size()),
            "theme" => s.theme = value.as_str().map(Theme::from_label).ok_or(format!("{name}: expected a theme"))?,
            "resume_after_pause" => s.resume_after_pause = feel()?,
            "after_video_ends" => s.after_video_ends = feel()?,
            _ => return Err(format!("unknown setting {name}")),
        }
    }
    log!("{name} = {value}");
    changed(app);
    match name {
        "enabled" => hub.tell_browsers_if_on(),
        "two_columns" => fit_window(app, value == true),
        "theme" => color_window(app),
        _ => {}
    }
    Ok(())
}

fn changed(app: &AppHandle) {
    let hub = app.state::<Hub>();
    let items = app.state::<MenuItems>();
    let s = hub.state.lock().unwrap();
    settings::save_state(&s);
    crate::sound_sources::configure(s.sound_sources(), s.enabled && s.resume_on_mute, s.pause_on_ring);
    let _ = items.enabled.set_checked(s.enabled);
    let _ = items.resume_media.set_checked(s.resume_media);
    let _ = items.resume_media.set_enabled(s.enabled);
    #[cfg(target_os = "macos")]
    let _ = app.state::<TrayIcon>().set_icon_with_as_template(Some(items.icon(s.enabled)), true);
    #[cfg(windows)]
    if let Some(tray) = tray(app) {
        let _ = tray.set_icon(Some(items.icon(s.enabled)));
    }
    drop(s);
    hub.changed();
}

// --- The settings window ---

/// Only with `tauri dev`: the installed app has its icon in the package, but here the Dock shows a
/// terminal, because Tauri sets the icon at startup, when we aren't in the Dock yet.
#[cfg(all(dev, target_os = "macos"))]
fn set_dock_icon() {
    unsafe extern "C" {
        fn af_set_dock_icon(data: *const u8, size: usize);
    }
    let icon = include_bytes!("../icons/icon.icns");
    unsafe { af_set_dock_icon(icon.as_ptr(), icon.len()) };
}

pub fn show_settings(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    // A menu bar app has no Dock icon: while the window is open it gets one, so you can find it
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    #[cfg(all(dev, target_os = "macos"))]
    set_dock_icon();
    #[cfg(windows)]
    follow_text_size(app);
    let _ = window.show();
    let _ = window.emit("opened", ()); // its lists follow what happens, also if macOS or Windows refuses the focus
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// For a page that loads after the window was shown.
#[tauri::command]
pub fn window_open(window: tauri::WebviewWindow) -> bool {
    window.is_visible().unwrap_or(false)
}

/// For something you should read. A window that is already open stays where it is, also behind others.
pub fn show_settings_if_closed(app: &AppHandle) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        if !app.get_webview_window("main").is_some_and(|window| window.is_visible().unwrap_or(false)) {
            show_settings(&app);
        }
    });
}

/// Closing the window only hides it: AudioFocus keeps running in the menu bar.
pub fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    // You may come back from a browser you have just opened for the first time
    if let WindowEvent::Focused(true) = event {
        std::thread::spawn(crate::native_host::register_new);
        #[cfg(target_os = "macos")]
        std::thread::spawn(crate::consent::look_again);
        #[cfg(windows)]
        if window.label() == "main" {
            follow_text_size(window.app_handle());
        }
    }
    // macOS went dark or light: with the System theme the glass follows
    #[cfg(target_os = "macos")]
    if let WindowEvent::ThemeChanged(_) = event {
        let app = window.app_handle();
        if app.try_state::<Hub>().is_some_and(|hub| hub.state.lock().unwrap().theme == Theme::System) {
            color_window(app);
        }
    }
    // The volumes of the icon close when you click anywhere else
    #[cfg(windows)]
    if window.label() == crate::panel::LABEL && matches!(event, WindowEvent::Focused(false)) {
        crate::panel::lost_focus(window.app_handle());
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        api.prevent_close();
        let _ = window.hide();
        crate::update::forget_failure();
        let _ = window.emit("closed", ()); // next time without the Feedback panel
        #[cfg(target_os = "macos")]
        let _ = window.app_handle().set_activation_policy(tauri::ActivationPolicy::Accessory);
    }
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn af_opens_at_login() -> i32;
    fn af_set_open_at_login(on: i32) -> i32;
}

#[cfg(target_os = "macos")]
fn opens_at_login() -> bool {
    unsafe { af_opens_at_login() == 1 }
}

#[cfg(target_os = "macos")]
fn set_open_at_login(on: bool) -> Result<(), String> {
    match unsafe { af_set_open_at_login(on as i32) } {
        0 => Ok(()),
        1 => Err("Only the installed AudioFocus can open at login, not this test version.".into()),
        2 => Err("Allow AudioFocus in System Settings → General → Login Items & Extensions.".into()),
        _ => Err("macOS didn't change it: try in System Settings → General → Login Items & Extensions.".into()),
    }
}

#[cfg(windows)]
use crate::login::opens_at_login;

#[derive(Serialize)]
struct Options {
    enabled: bool,
    open_at_login: bool,
    resume_media: bool,
    pause_on_ring: bool,
    fade_in: bool,
    forget_after: u16,
    resume_on_mute: bool,
    resume_previous_music: bool,
    two_columns: bool,
    theme: &'static str,
    resume_after_pause: &'static str,
    after_video_ends: &'static str,
}

#[derive(Serialize)]
pub struct View {
    options: Options,
    /// The window is made of glass: only on macOS. Elsewhere the page has a solid background
    glass: bool,
    transparency: u8,
    text_size: u8,
    /// The one of the computer, marked under the slider
    computer_text_size: u8,
    /// By theme: see `Look::solid`
    solid: std::collections::BTreeMap<&'static str, [u8; 2]>,
    resume_choices: Vec<&'static str>,
    ends_choices: Vec<&'static str>,
    apps: Vec<AppEntry>,
    /// All those the extension works in, on this system
    supported_browsers: Vec<&'static str>,
    /// The apps you told macOS not to let AudioFocus control, by their ID: it can't pause them
    refused: Vec<&'static str>,
    browsers: Vec<Browser>,
    /// Those not connected: if they are on this computer, the extension they had last time, and the store that has it
    other_browsers: Vec<(&'static str, bool, Option<String>, Option<&'static str>)>,
    first_start: bool,
    version: &'static str,
    /// The newer version, if there is one, and how the update is going
    update: Option<crate::update::UpdateView>,
    /// The volumes are those of the mixer of Windows. On macOS AudioFocus makes them, with a permission
    system_mixer: bool,
    /// macOS may show its purple dot in the menu bar now: explain it under the volumes
    purple_dot: bool,
}

/// Only after the audio permission worked, and not while macOS seems to refuse it: there is no dot to explain. Elsewhere the volume of
/// an app doesn't need it.
fn purple_dot() -> bool {
    #[cfg(target_os = "macos")]
    return crate::volume::may_listen() && !crate::volume::not_allowed();
    #[cfg(not(target_os = "macos"))]
    false
}

fn refused_apps() -> Vec<&'static str> {
    #[cfg(target_os = "macos")]
    return crate::consent::refused_apps();
    #[cfg(not(target_os = "macos"))]
    Vec::new()
}

/// Where you allow AudioFocus to control the other apps.
#[tauri::command]
pub fn open_automation_settings() -> Result<(), String> {
    let page = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Automation";
    std::process::Command::new("open").arg(page).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_view(hub: State<Hub>) -> View {
    let open_at_login = opens_at_login();
    let browsers: Vec<Browser> = hub.browsers.lock().unwrap().values().cloned().collect();
    let mut other_browsers = crate::native_host::browsers();
    let supported_browsers = other_browsers.iter().map(|(name, _)| *name).collect();
    other_browsers.retain(|(name, _)| !browsers.iter().any(|b| b.name == *name));
    other_browsers.sort_by_key(|(_, installed)| !installed); // what you have comes first
    let s = hub.state.lock().unwrap();
    let computer_text_size = nearest_text_size(system_text_size());
    View {
        options: Options {
            enabled: s.enabled,
            open_at_login,
            resume_media: s.resume_media,
            pause_on_ring: s.pause_on_ring,
            fade_in: s.fade_in,
            forget_after: s.forget_after,
            resume_on_mute: s.resume_on_mute,
            resume_previous_music: s.resume_previous_music,
            two_columns: s.two_columns,
            theme: s.theme.label(),
            resume_after_pause: s.resume_after_pause.label(),
            after_video_ends: s.after_video_ends.label(),
        },
        glass: cfg!(target_os = "macos"),
        transparency: s.transparency,
        text_size: your_text_size(s.text_size, computer_text_size).unwrap_or(computer_text_size),
        computer_text_size,
        solid: LOOKS.iter().map(|l| (l.name, l.solid)).collect(),
        resume_choices: RESUME_FEELS.iter().map(|f| f.label()).collect(),
        ends_choices: ENDS_FEELS.iter().map(|f| f.label()).collect(),
        apps: s.apps.clone(),
        supported_browsers,
        browsers,
        other_browsers: other_browsers
            .into_iter()
            .map(|(name, installed)| {
                let store = crate::native_host::store(name).map(|(store, _)| store);
                (name, installed, s.extensions.get(name).cloned(), store)
            })
            .collect(),
        first_start: settings::first_start(),
        version: env!("CARGO_PKG_VERSION"),
        update: crate::update::view(),
        system_mixer: cfg!(windows),
        purple_dot: purple_dot(),
        refused: refused_apps(),
    }
}

#[tauri::command]
pub fn set_option(app: AppHandle, name: String, value: Value) -> Result<(), String> {
    // Not ours to save: the system keeps it
    if name == "open_at_login" {
        log!("{name} = {value}");
        #[cfg(target_os = "macos")]
        return set_open_at_login(value == true);
        #[cfg(windows)]
        {
            crate::login::set(value == true)?;
            let hub = app.state::<Hub>();
            let mut s = hub.state.lock().unwrap();
            s.open_at_login = value == true;
            settings::save_state(&s);
            return Ok(());
        }
    }
    apply(&app, &name, &value)
}

#[tauri::command]
pub fn set_app_enabled(app: AppHandle, hub: State<Hub>, id: String, enabled: bool) -> Result<(), String> {
    {
        let mut s = hub.state.lock().unwrap();
        let entry = s.apps.iter_mut().find(|a| a.id == id).ok_or("unknown app")?;
        entry.enabled = enabled;
        if !enabled && s.paused.is_some_and(|p| p.id() == id) {
            s.paused = None;
        }
    }
    log!("app {id} enabled = {enabled}");
    changed(&app);
    Ok(())
}

/// The apps you can add. `look_again`: you opened the list of the installed ones, and may have a new one.
#[tauri::command]
pub async fn audio_apps(hub: State<'_, Hub>, look_again: Option<bool>) -> Result<Vec<Candidate>, String> {
    #[cfg(windows)]
    if look_again == Some(true) {
        crate::installed::read_again();
    }
    #[cfg(not(windows))]
    let _ = look_again;
    let known = hub.state.lock().unwrap().apps.clone();
    // Not on the main thread: looking an app up can take a moment the first time
    tauri::async_runtime::spawn_blocking(move || crate::apps::candidates(&known)).await.map_err(|e| e.to_string())
}

/// The symbol of an app, or of the system ("sf:gearshape.fill"), in white on clear, as a base64 PNG.
/// None if there is no such one.
#[tauri::command]
pub async fn app_symbol(id: String) -> Option<String> {
    // Not on the main thread: about 25 ms each
    tauri::async_runtime::spawn_blocking(move || crate::apps::symbol(&id)).await.ok()?
}

/// The page of our extension in the store of a browser, opened in that browser.
/// If you don't have it, in the one you use.
#[tauri::command]
pub async fn get_extension(name: String) -> Result<(), String> {
    let (_, page) = crate::native_host::store(&name).ok_or_else(|| format!("no extension page for {name}"))?;
    // Not on the main thread: the browser may take a moment to open
    let opened = tauri::async_runtime::spawn_blocking(move || crate::native_host::open_in(&name, page));
    if opened.await.map_err(|e| e.to_string())? { Ok(()) } else { open_page(page) }
}

/// In the browser you use.
pub fn open_page(page: &str) -> Result<(), String> {
    #[cfg(windows)]
    return if crate::win::open(page) { Ok(()) } else { Err("no browser opened".into()) };
    #[cfg(not(windows))]
    std::process::Command::new("open").arg(page).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn add_app(app: AppHandle, hub: State<Hub>, id: String, name: String, role: Role) -> Result<(), String> {
    // A built-in app comes back with our name and role
    let built_in = crate::apps::built_in(&id);
    let (name, role) = built_in.map_or((name, role), |(n, r)| (n.to_string(), r));
    // The window may still remember a game from a film it showed
    let game = crate::apps::game(&id);
    let role = if game.is_some() { Role::Sound } else { role };
    if role == Role::Music && built_in.is_none() {
        return Err("music apps can't be added yet: AudioFocus must know how to pause each one".into());
    }
    {
        let mut s = hub.state.lock().unwrap();
        if s.apps.iter().any(|a| a.id == id) {
            return Err("already in the list".into());
        }
        s.apps.push(AppEntry::new(id.clone(), name, role, true, built_in.is_none()));
    }
    log!("added app {id} ({role:?})");
    if let Some(game) = game {
        log!("{id} is the game {}: all its sounds count, a film or a voice chat in it too", game.name);
    }
    changed(&app);
    Ok(())
}

#[tauri::command]
pub fn remove_app(app: AppHandle, hub: State<Hub>, id: String) -> Result<(), String> {
    {
        let mut s = hub.state.lock().unwrap();
        let before = s.apps.len();
        s.apps.retain(|a| a.id != id);
        if s.apps.len() == before {
            return Err("unknown app".into());
        }
        if s.paused.is_some_and(|p| p.id() == id) {
            s.paused = None;
        }
    }
    log!("removed app {id}");
    changed(&app);
    Ok(())
}

/// One line of the volume list: the system's own sounds, an app playing now, or one you lowered.
#[derive(Serialize)]
pub struct MixerApp {
    id: String,
    name: String,
    /// 0...1
    volume: f32,
    playing: bool,
    error: Option<String>,
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn mixer_apps(window: tauri::WebviewWindow, hub: State<'_, Hub>) -> Result<Vec<MixerApp>, String> {
    let saved = hub.state.lock().unwrap().volumes.clone();
    // Not on the main thread: see audio_apps
    let playing = tauri::async_runtime::spawn_blocking(apps_playing).await.map_err(|e| e.to_string())?;
    let mut list: Vec<MixerApp> = playing
        .into_iter()
        .map(|app| MixerApp {
            volume: saved.iter().find(|v| v.id == app.id).map_or(1.0, |v| v.volume),
            error: crate::volume::error(&app.id),
            id: app.id,
            name: app.name,
            playing: true,
        })
        .collect();
    for v in saved {
        if !list.iter().any(|a| a.id == v.id) {
            list.push(MixerApp { error: crate::volume::error(&v.id), id: v.id, name: v.name, volume: v.volume, playing: false });
        }
    }
    list.sort_by_key(|a| a.name.to_lowercase());
    use crate::alert_volume::{known_and_look, ID, NAME};
    let volume = known_and_look(window.is_visible().unwrap_or(false));
    list.insert(0, MixerApp { id: ID.into(), name: NAME.into(), volume, playing: true, error: None });
    Ok(list)
}

/// The apps playing sound or using the microphone now, AudioFocus aside. Can take a moment.
#[cfg(target_os = "macos")]
pub fn apps_playing() -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    for (program, _) in crate::sound_sources::programs_using_audio() {
        if let Some(app) = crate::apps::find_app(&program) {
            if app.id != crate::apps::AUDIOFOCUS && !found.iter().any(|f| f.id == app.id) {
                found.push(app);
            }
        }
    }
    found
}

/// The same list on Windows, which knows the volume also of an app that is quiet now.
#[cfg(windows)]
#[tauri::command]
pub fn mixer_apps(hub: State<Hub>) -> Vec<MixerApp> {
    let mut list: Vec<MixerApp> = crate::volume::levels()
        .into_iter()
        .map(|l| MixerApp { id: l.id, name: l.name, volume: l.volume, playing: l.playing, error: None })
        .collect();
    // Those you lowered that aren't open
    for v in hub.state.lock().unwrap().volumes.iter() {
        if !crate::volume::is_full(v.volume) && !list.iter().any(|a| a.id == v.id) {
            list.push(MixerApp { id: v.id.clone(), name: v.name.clone(), volume: v.volume, playing: false, error: None });
        }
    }
    list
}

#[cfg(any(target_os = "macos", windows))]
#[tauri::command]
pub fn set_app_volume(hub: State<Hub>, id: String, name: String, volume: f32, save: bool) {
    change_volume(&hub, id, name, volume, save);
}

/// `save` is false while you drag the slider: the sound changes at once, the file at the end.
#[cfg(target_os = "macos")]
pub fn change_volume(hub: &Hub, id: String, name: String, volume: f32, save: bool) {
    let volume = volume.clamp(0.0, 1.0);
    if id == crate::alert_volume::ID {
        return crate::alert_volume::set(volume); // the system remembers it, not our settings
    }
    crate::volume::set(&id, volume);
    let mut s = hub.state.lock().unwrap();
    s.volumes.retain(|v| v.id != id);
    if !crate::volume::is_full(volume) {
        s.volumes.push(crate::settings::AppVolume { id: id.clone(), name, volume, outputs: Vec::new() });
    }
    if save {
        log!("volume {id} = {}%", (volume * 100.0).round());
        settings::save_state(&s);
    }
}

#[cfg(windows)]
pub fn change_volume(hub: &Hub, id: String, name: String, volume: f32, save: bool) {
    let volume = volume.clamp(0.0, 1.0);
    // Windows remembers the one of its own sounds, not our settings
    if id != crate::volume::SYSTEM {
        if save {
            log!("volume {id} = {}%", (volume * 100.0).round());
        }
        remember_volume(hub, &id, &name, volume, save);
    }
    crate::volume::set(&id, volume);
}

/// Your volume for an app, to give it the same one on another output or when it opens again.
#[cfg(windows)]
pub fn remember_volume(hub: &Hub, id: &str, name: &str, volume: f32, save: bool) {
    let mut s = hub.state.lock().unwrap();
    crate::volume_rules::remember(&mut s.volumes, id, name, volume);
    if save {
        settings::save_state(&s);
    }
}

/// See glass.m. Before the page has read its style, so right at the start.
#[cfg(target_os = "macos")]
pub fn allow_glass(app: &AppHandle) {
    unsafe extern "C" {
        fn af_allow_glass(webview: *mut std::ffi::c_void);
    }
    let Some(window) = app.get_webview_window("main") else { return };
    let _ = window.with_webview(|webview| unsafe { af_allow_glass(webview.inner()) });
}

/// As wide as the layout you chose needs. On the main thread.
#[cfg(target_os = "macos")]
pub fn fit_window(app: &AppHandle, two_columns: bool) {
    unsafe extern "C" {
        fn af_set_window_width(window: *mut std::ffi::c_void, width: f64);
    }
    let Some(window) = app.get_webview_window("main").and_then(|w| w.ns_window().ok()) else { return };
    unsafe { af_set_window_width(window, if two_columns { 880.0 } else { 620.0 }) };
}

/// The text size of Windows when the window got its size. 0: it has none yet.
#[cfg(windows)]
static FITTED_TEXT: std::sync::Mutex<f64> = std::sync::Mutex::new(0.0);

/// Bigger when the text of Windows is bigger, or the page would be cut; and never under the taskbar. The first time
/// it goes in the middle of the screen, then it stays where you put it.
#[cfg(windows)]
pub fn fit_window(app: &AppHandle, two_columns: bool) {
    use tauri::{LogicalSize, PhysicalPosition, PhysicalSize};
    let Some(window) = app.get_webview_window("main") else { return };
    let Some(monitor) = window.current_monitor().ok().flatten().or_else(|| window.primary_monitor().ok().flatten()) else { return };
    let (Ok(inner), Ok(outer), Ok(at)) = (window.inner_size(), window.outer_size(), window.outer_position()) else { return };
    let text = crate::win::text_scale();
    let before = std::mem::replace(&mut *FITTED_TEXT.lock().unwrap(), text);
    let placed = before != 0.0;
    let pixels = |size: f64| (size * monitor.scale_factor() * text).round() as i32;
    let frame = (outer.width.saturating_sub(inner.width) as i32, outer.height.saturating_sub(inner.height) as i32);
    let width = pixels(if two_columns { 880.0 } else { 860.0 }) + frame.0; // 860: with room for the menu on the left
    let height = if before == text { outer.height as i32 } else { pixels(700.0) + frame.1 };
    let free = monitor.work_area();
    let (left, width) = side(placed.then_some(at.x), width, free.position.x, free.size.width as i32);
    let (top, height) = side(placed.then_some(at.y), height, free.position.y, free.size.height as i32);
    let least = |size: f64, free: u32, frame: i32| least(size * text, free as i32 - frame, monitor.scale_factor());
    let _ = window.set_min_size(Some(LogicalSize::new(least(520.0, free.size.width, frame.0), least(420.0, free.size.height, frame.1))));
    let _ = window.set_size(PhysicalSize::new((width - frame.0) as u32, (height - frame.1) as u32));
    let _ = window.set_position(PhysicalPosition::new(left, top));
}

/// You changed "Make text bigger" in Windows while AudioFocus was open: the page grows by itself, the window doesn't.
#[cfg(windows)]
pub fn follow_text_size(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    // One without a size of its own: it follows when you put it back
    let no_size = window.is_minimized().unwrap_or(false) || window.is_maximized().unwrap_or(false);
    if no_size || *FITTED_TEXT.lock().unwrap() == crate::win::text_scale() {
        return;
    }
    let Some(two_columns) = app.try_state::<Hub>().map(|hub| hub.state.lock().unwrap().two_columns) else { return };
    fit_window(app, two_columns);
}

/// The smallest a side can get, but never more than the free part of the screen (in pixels). Not in pixels itself:
/// the window can go to a screen with another scale.
#[cfg(any(windows, test))]
fn least(size: f64, free: i32, scale: f64) -> f64 {
    size.min(f64::from(free) / scale)
}

/// Where a window starts and how long it is, along one side of the free part of the screen. `at`: where it is now,
/// None to have it in the middle.
#[cfg(any(windows, test))]
fn side(at: Option<i32>, length: i32, free_from: i32, free_length: i32) -> (i32, i32) {
    let length = length.min(free_length);
    let last = free_from + free_length - length;
    (at.unwrap_or(free_from + (free_length - length) / 2).clamp(free_from, last), length)
}

#[cfg(test)]
mod window_tests {
    use super::{least, side};

    #[test]
    fn the_window_stays_out_of_the_taskbar() {
        assert_eq!(side(None, 912, 0, 1040), (64, 912), "in the middle");
        assert_eq!(side(Some(159), 912, 0, 1040), (128, 912), "it would end under the taskbar");
        assert_eq!(side(Some(50), 912, 0, 1040), (50, 912), "where you put it");
        assert_eq!(side(None, 2000, 0, 1040), (0, 1040), "bigger than the screen");
        assert_eq!(side(Some(-1900), 800, -1920, 1920), (-1900, 800), "a screen on the left");
        assert_eq!(side(Some(10), 800, 48, 1000), (48, 800), "a taskbar on the left");
    }

    #[test]
    fn the_smallest_size_is_the_same_on_every_screen() {
        assert_eq!(least(520.0, 3840, 2.0), 520.0, "not 1040, the pixels of this screen");
        assert_eq!(least(520.0, 1920, 1.0), 520.0);
        assert_eq!(least(420.0 * 2.25, 1040, 1.25), 832.0, "big text: not taller than the screen");
    }
}

/// What the Transparency slider (0...100) does to a theme. At 0 the page has a solid color behind
/// itself, which goes away between the two values of `solid` (main.ts); from the second one on,
/// the glass loses its own color, and at 100 has none. At 50 every theme is as designed.
struct Look {
    name: &'static str,
    solid: [u8; 2],
    glass: [u8; 4],
}

const LOOKS: [Look; 3] = [
    // The window backgrounds of macOS. Hardly any color when light: the glass is already light
    Look { name: "dark", solid: [0, 50], glass: [0x1e, 0x1e, 0x1e, 0x80] },
    Look { name: "light", solid: [0, 50], glass: [0xec, 0xec, 0xec, 0x26] },
    Look { name: "vinyl", solid: [0, 50], glass: [0x10, 0x10, 0x14, 0x80] },
];

impl Look {
    fn of(theme: Theme) -> &'static Look {
        let name = match theme {
            #[cfg(target_os = "macos")]
            Theme::System if system_is_dark() => "dark",
            Theme::System => "light",
            t => t.label(),
        };
        LOOKS.iter().find(|l| l.name == name).unwrap_or(&LOOKS[0])
    }

    /// The color of the glass, red green blue alpha from 0 to 1.
    fn glass_at(&self, transparency: u8) -> [f64; 4] {
        let gone = self.solid[1];
        let over = transparency.saturating_sub(gone) as f64 / (100 - gone) as f64;
        let [r, g, b, a] = self.glass.map(|c| c as f64 / 255.0);
        [r, g, b, a * (1.0 - over.min(1.0))]
    }
}

#[cfg(target_os = "macos")]
fn system_is_dark() -> bool {
    unsafe extern "C" {
        fn af_system_is_dark() -> i32;
    }
    unsafe { af_system_is_dark() == 1 }
}

/// `save` is false while you drag the slider: the window changes at once, the file at the end.
#[tauri::command]
pub fn set_transparency(app: AppHandle, hub: State<Hub>, value: u8, save: bool) {
    let value = value.min(100);
    let theme = {
        let mut s = hub.state.lock().unwrap();
        s.transparency = value;
        if save {
            settings::save_state(&s);
        }
        s.theme
    };
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn af_set_glass_tint(window: *mut std::ffi::c_void, red: f64, green: f64, blue: f64, alpha: f64);
        }
        if let Some(Ok(pointer)) = app.get_webview_window("main").map(|w| w.ns_window()) {
            let [r, g, b, a] = Look::of(theme).glass_at(value);
            unsafe { af_set_glass_tint(pointer, r, g, b, a) };
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, theme);
}

/// The glass and the menus of the window; the page does its own part (style.css).
#[cfg(target_os = "macos")]
pub fn color_window(app: &AppHandle) {
    use tauri::window::{Color, Effect, EffectState, EffectsBuilder};
    unsafe extern "C" {
        fn af_set_window_appearance(window: *mut std::ffi::c_void, mode: i32);
    }
    let Some(window) = app.get_webview_window("main") else { return };
    let (theme, look, transparency) = {
        let hub = app.state::<Hub>();
        let s = hub.state.lock().unwrap();
        let look = Look::of(s.theme);
        (s.theme, look, s.transparency)
    };
    let appearance = match theme {
        Theme::System => 0, // as macOS is
        Theme::Light => 1,
        _ => 2, // dark
    };
    if let Ok(pointer) = window.ns_window() {
        unsafe { af_set_window_appearance(pointer, appearance) };
    }
    let [r, g, b, a] = look.glass_at(transparency).map(|c| (c * 255.0).round() as u8);
    let glass = EffectsBuilder::new().effects([Effect::LiquidGlassRegular, Effect::HudWindow]).state(EffectState::Active).color(Color(r, g, b, a));
    if let Err(e) = window.set_effects(glass.build()) {
        log!("window color: {e}");
    }
}

/// The title bar, which Windows draws; the page does the rest.
#[cfg(not(target_os = "macos"))]
pub fn color_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    let theme = match app.state::<Hub>().state.lock().unwrap().theme {
        Theme::System => None,
        Theme::Light => Some(tauri::Theme::Light),
        _ => Some(tauri::Theme::Dark),
    };
    if let Err(e) = window.set_theme(theme) {
        log!("window color: {e}");
    }
}

/// See trackpad.m.
#[cfg(target_os = "macos")]
pub fn watch_trackpad() {
    unsafe extern "C" {
        fn af_trackpad_watch();
    }
    unsafe { af_trackpad_watch() };
}

/// The gesture going on moves a slider of the window.
#[tauri::command]
pub fn trackpad_on_slider() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn af_trackpad_on_slider();
        }
        unsafe { af_trackpad_on_slider() };
    }
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn audio_devices() -> Vec<crate::devices::Device> {
    crate::devices::list()
}

#[cfg(target_os = "macos")]
#[tauri::command]
pub fn set_audio_device(id: u32, output: bool) -> Result<(), String> {
    log!("default {} device → {id}", if output { "output" } else { "input" });
    crate::devices::set_default(id, output)
}

#[cfg(windows)]
#[tauri::command]
pub async fn audio_devices() -> Vec<crate::devices::Device> {
    // The window asks every 2 seconds: the same error goes in the log once
    static FAILED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    // Not on the main thread: see audio_apps
    let answer = tauri::async_runtime::spawn_blocking(crate::devices::list).await.map_err(|e| e.to_string());
    let (devices, error) = match answer.and_then(|list| list.map_err(|e| e.to_string())) {
        Ok(devices) => (devices, String::new()),
        Err(e) => (Vec::new(), e),
    };
    let mut failed = FAILED.lock().unwrap();
    if !error.is_empty() && *failed != error {
        log!("devices: {error}");
    }
    *failed = error;
    devices
}

#[cfg(windows)]
#[tauri::command]
pub async fn set_audio_device(id: String, output: bool) -> Result<(), String> {
    log!("default {} device → {id}", if output { "output" } else { "input" });
    tauri::async_runtime::spawn_blocking(move || crate::devices::set_default(&id, output)).await.map_err(|e| e.to_string())?
}
