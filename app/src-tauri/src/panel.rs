// The small window with the volumes that a click on our icon opens on Windows, where a menu can't have
// sliders. It has what the menu of macOS has (volume_menu.m). The page is volumes.html.
use std::time::{Duration, Instant};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};

/// In pixels of the screen.
#[derive(Debug, Clone, Copy)]
struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

/// Where the window goes: above our icon or, if the taskbar is on top, below it, and always inside
/// `free`, the part of the screen without the taskbar. Its left and top, and its height if there is
/// room for less.
fn place(icon: Area, width: f64, height: f64, free: Area, gap: f64) -> (f64, f64, f64) {
    let height = height.min(free.bottom - free.top - 2.0 * gap);
    let left = (icon.left + icon.right - width) / 2.0;
    let above = icon.top - gap - height;
    let top = if above < free.top { icon.bottom + gap } else { above };
    let inside = |at: f64, from: f64, to: f64| at.min(to - gap).max(from + gap);
    (inside(left, free.left, free.right - width), inside(top, free.top, free.bottom - height), height)
}

/// Pressing the left button on our icon (true) or letting it go (false). The second press of a double click has an
/// event of its own.
fn press(event: &TrayIconEvent) -> Option<bool> {
    match event {
        TrayIconEvent::Click { button: MouseButton::Left, button_state, .. } => Some(*button_state == MouseButtonState::Down),
        TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => Some(true),
        _ => None,
    }
}

/// What a click on the icon does: opens the window, or closes it.
struct Clicks {
    /// You clicked the icon, and the page is getting ready
    opening: bool,
    closed: Option<Instant>,
    /// It was open when you pressed the icon: letting go doesn't open it again
    was_open: bool,
}

impl Clicks {
    fn pressed(&mut self, shown: bool, now: Instant) {
        // Pressing the icon takes the focus away from the window, which closes just before we get here
        let just_closed = self.closed.is_some_and(|at| now.duration_since(at) < Duration::from_millis(300));
        self.was_open = shown || self.opening || just_closed;
    }

    /// Returns true to open the window, false to close it.
    fn let_go(&mut self) -> bool {
        self.opening = !std::mem::take(&mut self.was_open);
        self.opening
    }

    fn close(&mut self, now: Instant) {
        self.closed = Some(now);
        self.opening = false;
    }
}

#[cfg(windows)]
pub use windows_only::*;

#[cfg(windows)]
mod windows_only {
    use super::{Area, Clicks, place, press};
    use crate::state::Hub;
    use serde::Serialize;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use tauri::tray::TrayIconEvent;
    use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};

    /// Its label in tauri.windows.conf.json
    pub const LABEL: &str = "volumes";

    struct Panel {
        icon: Area,
        /// What the page needs, in pixels of the screen
        size: (f64, f64),
        clicks: Clicks,
    }

    static PANEL: Mutex<Panel> = Mutex::new(Panel {
        icon: Area { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 },
        size: (300.0, 200.0),
        clicks: Clicks { opening: false, closed: None, was_open: false },
    });

    /// Windows 11 rounds the corners, and draws the edge. Windows 10 can't.
    static ROUND: AtomicBool = AtomicBool::new(false);

    fn window(app: &AppHandle) -> Option<WebviewWindow> {
        app.get_webview_window(LABEL)
    }

    pub fn init(app: &AppHandle) {
        let Some(hwnd) = window(app).and_then(|window| window.hwnd().ok()) else { return log!("no window for the volumes") };
        let corners = DWMWCP_ROUND;
        let round = unsafe {
            DwmSetWindowAttribute(HWND(hwnd.0), DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corners).cast(), size_of_val(&corners) as u32)
        };
        ROUND.store(round.is_ok(), Ordering::Relaxed);
    }

    pub fn on_icon(app: &AppHandle, event: TrayIconEvent) {
        let Some(pressed) = press(&event) else { return };
        let shown = window(app).is_some_and(|window| window.is_visible().unwrap_or(false));
        let mut panel = PANEL.lock().unwrap();
        if pressed {
            return panel.clicks.pressed(shown, Instant::now());
        }
        if !panel.clicks.let_go() {
            drop(panel);
            return close(app);
        }
        let TrayIconEvent::Click { rect, .. } = event else { return };
        let (at, size) = (rect.position.to_physical::<f64>(1.0), rect.size.to_physical::<f64>(1.0));
        panel.icon = Area { left: at.x, top: at.y, right: at.x + size.width, bottom: at.y + size.height };
        drop(panel);
        let _ = app.emit_to(LABEL, "panel-open", ());
        // It opens when the page has drawn the volumes of now (panel_fit). If that takes long, as it is
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            show(&app);
        });
    }

    /// Only if you have just clicked the icon.
    fn show(app: &AppHandle) {
        let Some(window) = window(app) else { return };
        if !std::mem::take(&mut PANEL.lock().unwrap().clicks.opening) {
            return;
        }
        put_in_place(&window);
        let _ = window.show();
        let _ = window.set_focus();
    }

    /// You clicked somewhere else. Not if it's hidden: right after AudioFocus starts Windows gives it the focus, and
    /// the first click on the icon takes it away without closing anything.
    pub fn lost_focus(app: &AppHandle) {
        if window(app).is_some_and(|window| window.is_visible().unwrap_or(false)) {
            close(app);
        }
    }

    pub fn close(app: &AppHandle) {
        PANEL.lock().unwrap().clicks.close(Instant::now());
        if let Some(window) = window(app) {
            let _ = window.hide();
        }
        let _ = app.emit_to(LABEL, "panel-closed", ());
    }

    fn put_in_place(window: &WebviewWindow) {
        let (icon, (width, height)) = {
            let panel = PANEL.lock().unwrap();
            (panel.icon, panel.size)
        };
        let (x, y) = ((icon.left + icon.right) / 2.0, (icon.top + icon.bottom) / 2.0);
        let monitors = window.available_monitors().unwrap_or_default();
        let has_icon = |monitor: &&tauri::Monitor| {
            let (at, size) = (monitor.position(), monitor.size());
            (0.0..f64::from(size.width)).contains(&(x - f64::from(at.x))) && (0.0..f64::from(size.height)).contains(&(y - f64::from(at.y)))
        };
        let Some(monitor) = monitors.iter().find(has_icon).or(monitors.first()) else { return };
        let free = monitor.work_area();
        let (left, top) = (f64::from(free.position.x), f64::from(free.position.y));
        let free = Area { left, top, right: left + f64::from(free.size.width), bottom: top + f64::from(free.size.height) };
        let (left, top, height) = place(icon, width, height, free, 8.0 * monitor.scale_factor());
        // First on the right screen: going to one with another scale changes the size
        let _ = window.set_position(PhysicalPosition::new(left.round() as i32, top.round() as i32));
        let _ = window.set_size(PhysicalSize::new(width.ceil() as u32, height.ceil() as u32));
    }

    // --- What the page asks ---

    #[derive(Serialize)]
    pub struct PanelView {
        enabled: bool,
        resume_media: bool,
        update: Option<crate::update::UpdateView>,
        /// Like the taskbar, not like the windows
        light: bool,
        round: bool,
        apps: Vec<Row>,
    }

    #[derive(Serialize)]
    struct Row {
        id: String,
        name: String,
        volume: f32,
        playing: bool,
    }

    #[tauri::command]
    pub fn panel_view(hub: State<Hub>) -> PanelView {
        let apps = crate::volume::levels().into_iter().map(|l| Row { id: l.id, name: l.name, volume: l.volume, playing: l.playing }).collect();
        let s = hub.state.lock().unwrap();
        PanelView {
            enabled: s.enabled,
            resume_media: s.resume_media,
            update: crate::update::view(),
            light: crate::win::taskbar_is_light(),
            round: ROUND.load(Ordering::Relaxed),
            apps,
        }
    }

    /// The page is drawn, and needs this many pixels of the screen.
    #[tauri::command]
    pub fn panel_fit(app: AppHandle, width: f64, height: f64) {
        let opening = {
            let mut panel = PANEL.lock().unwrap();
            panel.size = (width, height);
            panel.clicks.opening
        };
        if opening {
            show(&app);
        } else if let Some(window) = window(&app) && window.is_visible().unwrap_or(false) {
            put_in_place(&window);
        }
    }

    /// Esc, or a line that is also in the menu: "settings", "update" or "quit".
    #[tauri::command]
    pub fn panel_close(app: AppHandle, then: Option<String>) {
        close(&app);
        if let Some(id) = then {
            crate::ui::on_menu(&app, &id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area { left: 0.0, top: 0.0, right: 1920.0, bottom: 1080.0 };

    fn icon(left: f64, top: f64) -> Area {
        Area { left, top, right: left + 24.0, bottom: top + 24.0 }
    }

    #[test]
    fn it_opens_next_to_the_icon_wherever_the_taskbar_is() {
        let below = place(icon(1600.0, 1048.0), 300.0, 400.0, Area { bottom: 1040.0, ..SCREEN }, 8.0);
        assert_eq!(below, (1462.0, 632.0, 400.0), "taskbar at the bottom: above it");
        let corner = place(icon(1890.0, 1048.0), 300.0, 400.0, Area { bottom: 1040.0, ..SCREEN }, 8.0);
        assert_eq!(corner.0, 1612.0, "not out of the screen");
        let top = place(icon(1600.0, 8.0), 300.0, 400.0, Area { top: 40.0, ..SCREEN }, 8.0);
        assert_eq!(top, (1462.0, 48.0, 400.0));
        let left = place(icon(20.0, 900.0), 300.0, 400.0, Area { left: 62.0, ..SCREEN }, 8.0);
        assert_eq!(left, (70.0, 492.0, 400.0));
        let right = place(icon(1880.0, 900.0), 300.0, 400.0, Area { right: 1858.0, ..SCREEN }, 8.0);
        assert_eq!(right, (1550.0, 492.0, 400.0));
    }

    #[test]
    fn the_second_of_two_quick_clicks_closes_it() {
        let (id, position, rect) = (|| "main".into(), tauri::PhysicalPosition::default(), tauri::Rect::default());
        let click = |button, button_state| TrayIconEvent::Click { id: id(), position, rect, button, button_state };
        let double = |button| TrayIconEvent::DoubleClick { id: id(), position, rect, button };
        assert_eq!(press(&click(MouseButton::Right, MouseButtonState::Down)), None, "that one opens the menu");
        assert_eq!(press(&double(MouseButton::Right)), None);

        let now = Instant::now();
        // What Windows sends. The window may be on the screen at the second press, or still getting ready
        for shown in [true, false] {
            let mut clicks = Clicks { opening: false, closed: None, was_open: false };
            assert_eq!(press(&click(MouseButton::Left, MouseButtonState::Down)), Some(true));
            clicks.pressed(false, now);
            assert_eq!(press(&click(MouseButton::Left, MouseButtonState::Up)), Some(false));
            assert!(clicks.let_go(), "the first one opens it");
            clicks.opening = !shown;
            assert_eq!(press(&double(MouseButton::Left)), Some(true));
            clicks.pressed(shown, now + Duration::from_millis(200));
            assert!(!clicks.let_go(), "the second one closes it");
            clicks.close(now + Duration::from_millis(250));
            clicks.pressed(false, now + Duration::from_secs(1));
            assert!(clicks.let_go(), "and later it opens again");
        }
    }

    #[test]
    fn on_a_second_screen_and_with_many_apps() {
        let second = Area { left: -1920.0, top: 200.0, right: 0.0, bottom: 1240.0 };
        let (left, top, height) = place(icon(-60.0, 1248.0), 300.0, 5000.0, second, 8.0);
        assert_eq!((left, top, height), (-308.0, 208.0, 1024.0), "as tall as the screen at most");
    }
}
