// What only Windows needs: one AudioFocus at a time, the color of the taskbar, the version of Windows, opening
// an address and which programs are installed.
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, GetLastError, HANDLE};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_SZ,
    RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegSetKeyValueW,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

// --- One AudioFocus at a time ---

static RUNNING: AtomicIsize = AtomicIsize::new(0);

/// The name stays taken as long as this AudioFocus runs: Windows frees it when we quit or crash.
pub fn already_running() -> bool {
    unsafe {
        let taken = CreateMutexW(None, false, w!(r"Local\AudioFocus-running"));
        let already = GetLastError() == ERROR_ALREADY_EXISTS;
        RUNNING.store(taken.as_ref().map_or(0, |name| name.0 as isize), Ordering::Relaxed);
        taken.is_ok() && already
    }
}

/// For an AudioFocus that opens while this one closes: it finds the name free.
pub fn stop_running() {
    let name = RUNNING.swap(0, Ordering::Relaxed);
    if name != 0 {
        let _ = unsafe { CloseHandle(HANDLE(name as *mut _)) };
    }
}

// --- The taskbar, where our icon is ---

const COLORS: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

/// The taskbar has its own choice, apart from the one of the windows.
pub fn taskbar_is_light() -> bool {
    let mut light = 0u32;
    let mut size = size_of::<u32>() as u32;
    let found = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, COLORS, w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut light).cast()), Some(&mut size))
    };
    found == ERROR_SUCCESS && light != 0
}

/// Calls `changed` every time you change the colors of Windows.
pub fn watch_colors(changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let mut key = HKEY::default();
        if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, COLORS, 0, KEY_NOTIFY, &mut key) } != ERROR_SUCCESS {
            return log!("can't follow the colors of Windows");
        }
        // Waits here until something changes
        while unsafe { RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_LAST_SET, None, false) } == ERROR_SUCCESS {
            changed();
        }
    });
}

/// "Make text bigger" in the settings of Windows: from 1 to 2.25.
pub fn text_scale() -> f64 {
    let mut percent = 0u32;
    let mut size = size_of::<u32>() as u32;
    let key = w!(r"Software\Microsoft\Accessibility");
    let found = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("TextScaleFactor"), RRF_RT_REG_DWORD, None, Some((&raw mut percent).cast()), Some(&mut size)) };
    if found == ERROR_SUCCESS { f64::from(percent.clamp(100, 225)) / 100.0 } else { 1.0 } // not there until you change it
}

// --- The version ---

/// E.g. "Windows 11 24H2 (build 26100)". Windows 11 still calls itself 10 in the registry: the build says it.
pub fn version() -> String {
    let read = |value| registry_text(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), value).unwrap_or_default();
    let build = read(w!("CurrentBuild"));
    let name = if build.parse::<u32>().is_ok_and(|build| build >= 22000) { "11" } else { "10" };
    format!("Windows {name} {} (build {build})", read(w!("DisplayVersion")))
}

/// Opens an address, e.g. "mailto:…", with the program for it. False if there is none.
pub fn open(address: &str) -> bool {
    let address: Vec<u16> = address.encode_utf16().chain([0]).collect();
    let answer = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(address.as_ptr()), None, None, SW_SHOWNORMAL) };
    answer.0 as usize > 32 // up to 32 are errors
}

/// Opens an address with this program, e.g. "msedge.exe". False if it didn't start.
pub fn open_with(program: &str, address: &str) -> bool {
    let (program, address) = (HSTRING::from(program), HSTRING::from(address));
    let answer = unsafe { ShellExecuteW(None, w!("open"), &program, &address, None, SW_SHOWNORMAL) };
    answer.0 as usize > 32
}

// --- Installed programs ---

/// Programs tell Windows where they are, by the name of their file: for the whole computer or only for you.
pub fn is_installed(program: &str) -> bool {
    let key = HSTRING::from(format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{program}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().any(|root| {
        // Some leave the key behind when you remove them
        registry_text(root, PCWSTR(key.as_ptr()), PCWSTR::null()).is_some_and(|path| Path::new(path.trim_matches('"')).exists())
    })
}

// --- The registry ---

fn registry_text(root: HKEY, key: PCWSTR, value: PCWSTR) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let found = unsafe { RegGetValueW(root, key, value, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size)) };
    let end = text.iter().position(|&c| c == 0)?;
    (found == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..end]))
}

/// Of your own part, HKEY_CURRENT_USER, like the ones below.
pub fn your_text(key: PCWSTR, value: PCWSTR) -> Option<String> {
    registry_text(HKEY_CURRENT_USER, key, value)
}

pub fn your_bytes(key: PCWSTR, value: PCWSTR) -> Option<Vec<u8>> {
    let mut bytes = [0u8; 64];
    let mut size = bytes.len() as u32;
    let found = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, value, RRF_RT_REG_BINARY, None, Some(bytes.as_mut_ptr().cast()), Some(&mut size)) };
    (found == ERROR_SUCCESS).then(|| bytes[..size as usize].to_vec())
}

/// Creates the key if it isn't there. A null `value` is the default one.
pub fn write_text(key: PCWSTR, value: PCWSTR, text: &OsStr) -> Result<(), String> {
    let text: Vec<u16> = text.encode_wide().chain([0]).collect();
    let result = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, value, REG_SZ.0, Some(text.as_ptr().cast()), (text.len() * 2) as u32) };
    if result == ERROR_SUCCESS { Ok(()) } else { Err(format!("{result:?}")) }
}

/// Fine also if it wasn't there.
pub fn forget(key: PCWSTR, value: PCWSTR) -> Result<(), String> {
    let result = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, value) };
    if result == ERROR_SUCCESS || result == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(format!("{result:?}")) }
}
