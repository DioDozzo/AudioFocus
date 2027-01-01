// The programs behind the sounds: which app a process is, and its name as you know it.
use crate::apps::{made_for, plays_for_its_opener};
use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, SIZE, UNICODE_STRING};
use windows::Win32::Graphics::Gdi::{
    BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC,
};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY, SIIGBF_ICONONLY};
use windows::core::{HSTRING, PWSTR};

#[derive(Debug, Clone)]
pub struct App {
    /// The file name of its program in small letters, e.g. "spotify.exe": the folder may change with
    /// every update
    pub id: String,
    pub name: String,
    /// Its first process: another one means it was closed and opened again
    pub pid: u32,
    /// It comes with Windows, like the program that shows the notifications
    pub of_windows: bool,
}

/// The apps `app_of` has found, by ID.
static SEEN: LazyLock<Mutex<HashMap<String, App>>> = LazyLock::new(Default::default);

pub fn seen(id: &str) -> Option<App> {
    SEEN.lock().unwrap().get(id).cloned()
}

/// Where Windows keeps the icon of each app we have seen: a program, or an app of the Store.
static SHELL_NAMES: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

/// The app a process belongs to. None if Windows doesn't tell, or if it's AudioFocus.
pub fn app_of(pid: u32) -> Option<App> {
    let mut pid = pid;
    let mut path = program_path(pid)?;
    if plays_for_its_opener(&file_name(&path)) {
        let helper = pid;
        let parents = parents();
        for _ in 0..8 {
            let Some(&parent) = parents.get(&pid) else { break };
            let Some(of_parent) = program_path(parent) else { break };
            (pid, path) = (parent, of_parent);
            if !plays_for_its_opener(&file_name(&path)) {
                break;
            }
        }
        // The web pages of Teams are opened by explorer.exe (seen on 25 Dec), but they say which app they are made for
        if (plays_for_its_opener(&file_name(&path)) || is_of_windows(&path))
            && let Some(app) = command_line(helper).as_deref().and_then(made_for)
            // Windows doesn't let us read the ones of another account
            && let Some(opened) = open(&[&app]).into_iter().find_map(|pid| Some((pid, program_path(pid)?)))
        {
            (pid, path) = opened;
        }
    }
    let id = file_name(&path);
    if std::env::current_exe().is_ok_and(|me| file_name(&me.to_string_lossy()) == id) {
        return None;
    }
    let store = store_name(pid);
    let (store, id) = match store.as_deref().and_then(crate::media_rules::of_package) {
        Some((app, id)) => (Some(app.to_string()), id.to_string()),
        None => (store, id),
    };
    let store = store.map(|app| format!(r"shell:AppsFolder\{app}"));
    let name = store
        .as_deref()
        .and_then(shown_name)
        .or_else(|| description(&path))
        .unwrap_or_else(|| path.rsplit('\\').next().unwrap_or(&path).trim_end_matches(".exe").to_string());
    let of_windows = is_of_windows(&path);
    SHELL_NAMES.lock().unwrap().insert(id.clone(), store.unwrap_or(path));
    let app = App { id, name, pid: first_process(pid), of_windows };
    SEEN.lock().unwrap().insert(app.id.clone(), app.clone());
    Some(app)
}

/// The process of the same program that opened this one, and so on: the apps made with Chromium, like
/// Discord, play from a helper that comes and goes.
fn first_process(mut pid: u32) -> u32 {
    let parents = parents();
    let program = program_path(pid);
    for _ in 0..8 {
        match parents.get(&pid) {
            Some(&parent) if parent != 0 && program.is_some() && program_path(parent) == program => pid = parent,
            _ => break,
        }
    }
    pid
}

fn file_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or(path).to_lowercase()
}

fn with_process<T>(pid: u32, ask: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let answer = ask(process);
        let _ = CloseHandle(process);
        answer
    }
}

fn program_path(pid: u32) -> Option<String> {
    with_process(pid, |process| {
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length) }.ok()?;
        Some(String::from_utf16_lossy(&path[..length as usize]))
    })
}

fn is_of_windows(path: &str) -> bool {
    std::env::var("SystemRoot").is_ok_and(|windows| path.to_lowercase().starts_with(&format!(r"{}\", windows.to_lowercase())))
}

/// What a program was opened with.
fn command_line(pid: u32) -> Option<String> {
    with_process(pid, |process| {
        // A UNICODE_STRING, and then the text it points to: at most 64 KB
        let mut answer = vec![0u64; 9 * 1024];
        let size = (answer.len() * size_of::<u64>()) as u32;
        unsafe {
            NtQueryInformationProcess(process, ProcessCommandLineInformation, answer.as_mut_ptr().cast(), size, &mut 0).ok().ok()?;
            let text = &*answer.as_ptr().cast::<UNICODE_STRING>();
            if text.Buffer.is_null() {
                return None;
            }
            Some(String::from_utf16_lossy(std::slice::from_raw_parts(text.Buffer.0, text.Length as usize / 2)))
        }
    })
}

#[test]
fn reads_what_a_program_was_opened_with() {
    let read = command_line(std::process::id()).unwrap();
    assert!(std::env::args().all(|argument| read.contains(&argument)), "{read}");
}

/// How Windows calls an app of the Store. None for the other programs.
fn store_name(pid: u32) -> Option<String> {
    with_process(pid, |process| {
        let mut name = [0u16; 512];
        let mut length = name.len() as u32; // with the zero at the end
        let found = unsafe { GetApplicationUserModelId(process, &mut length, PWSTR(name.as_mut_ptr())) };
        (found == ERROR_SUCCESS && length > 1).then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
    })
}

/// Every process running now and the one that opened it.
fn parents() -> HashMap<u32, u32> {
    processes().into_iter().map(|(pid, parent, _)| (pid, parent)).collect()
}

/// The open processes of these programs.
pub fn open(programs: &[&str]) -> BTreeSet<u32> {
    processes().into_iter().filter(|(_, _, name)| programs.contains(&name.as_str())).map(|(pid, ..)| pid).collect()
}

/// Every process running now, the one that opened it, and the file name of its program in small letters.
fn processes() -> Vec<(u32, u32, String)> {
    let mut processes = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return processes };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = Process32FirstW(snapshot, &mut entry);
        while found.is_ok() {
            let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
            processes.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
            found = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
    }
    processes
}

/// The name in the Start menu of an app of the Store.
fn shown_name(shell_name: &str) -> Option<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(shell_name), None).ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        text.filter(|text| !text.trim().is_empty())
    }
}

/// The name a program gives itself: "Google Chrome" for chrome.exe.
fn description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut info = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, 0, size, info.as_mut_ptr().cast()).ok()?;
        let ask = |what: &str| {
            let (mut found, mut length) = (std::ptr::null_mut(), 0u32);
            let ok = VerQueryValueW(info.as_ptr().cast(), &HSTRING::from(what), &mut found, &mut length);
            (ok.as_bool() && !found.is_null() && length > 0).then_some((found.cast::<u16>().cast_const(), length as usize))
        };
        // The texts are by language: the first one it has
        let (language, _) = ask(r"\VarFileInfo\Translation")?;
        let (language, letters) = (language.read_unaligned(), language.add(1).read_unaligned());
        let (text, length) = ask(&format!(r"\StringFileInfo\{language:04x}{letters:04x}\FileDescription"))?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        let text = text.trim_end_matches('\0').trim();
        (!text.is_empty()).then(|| text.to_string())
    }
}

// --- The symbols ---

/// The symbol of an app in the lists, as a base64 PNG. Kept in a file too, for when the app is closed.
pub fn symbol(id: &str) -> Option<String> {
    use base64::Engine;
    static MADE: LazyLock<Mutex<HashMap<String, Vec<u8>>>> = LazyLock::new(Default::default);
    if id.contains(['\\', '/', ':']) {
        return None; // "sf:…" is a symbol of macOS, and the ID becomes the name of a file
    }
    let made = MADE.lock().unwrap().get(id).cloned();
    let file = crate::settings::settings_path().join("symbols").join(format!("{id}.png"));
    let png = made.or_else(|| {
        let heard = SHELL_NAMES.lock().unwrap().get(id).cloned();
        if heard.is_none() && let Ok(png) = std::fs::read(&file) {
            return Some(png);
        }
        // Then the Start menu. An app that isn't there, like one you only copied: its program, if it's open
        let place = heard.or_else(|| crate::installed::icon_of(id)).or_else(|| {
            let app = open(&[id]).into_iter().find_map(app_of)?;
            SHELL_NAMES.lock().unwrap().get(&app.id).cloned()
        });
        let png = match place.ok_or("not in the Start menu, nor open".to_string()).and_then(symbol_at) {
            Ok(png) => png,
            Err(why) => {
                log!("{id}: no symbol: {why}");
                return None;
            }
        };
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(&file, &png);
        MADE.lock().unwrap().insert(id.to_string(), png.clone());
        Some(png)
    })?;
    Some(base64::engine::general_purpose::STANDARD.encode(png))
}

/// The symbol of the app that is there, as a PNG, or why there is none.
pub fn symbol_at(shell_name: String) -> Result<Vec<u8>, String> {
    let pixels = with_shell(move || icon(&shell_name)).ok_or("no answer from Windows")??;
    crate::glyph::png(&pixels).ok_or("its icon is empty".into())
}

/// The part of Windows with the apps and their icons wants a thread that talks only to it.
pub fn with_shell<T: Send + 'static>(ask: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let answer = std::thread::spawn(move || {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok().ok()?;
        let answer = ask();
        unsafe { CoUninitialize() };
        Some(answer)
    });
    answer.join().ok().flatten()
}

/// The icon of a program or of an app of the Store, as glyph.rs wants it.
fn icon(shell_name: &str) -> Result<Vec<u8>, String> {
    const SIDE: i32 = crate::glyph::SIDE as i32;
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(shell_name), None).map_err(|e| format!("not found: {e}"))?;
        let bitmap = item.GetImage(SIZE { cx: SIDE, cy: SIDE }, SIIGBF_ICONONLY).map_err(|e| format!("no icon: {e}"))?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIDE,
                biHeight: -SIDE, // the first row on top
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; crate::glyph::SIDE * crate::glyph::SIDE * 4];
        let mut size = BITMAP::default();
        let asked = GetObjectW(bitmap, size_of::<BITMAP>() as i32, Some((&raw mut size).cast()));
        let screen = GetDC(None);
        let rows = GetDIBits(screen, bitmap, 0, SIDE as u32, Some(pixels.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, screen);
        let _ = DeleteObject(bitmap);
        if asked == 0 || (size.bmWidth, size.bmHeight.abs()) != (SIDE, SIDE) || rows != SIDE {
            return Err(format!("its icon is {} × {}, {rows} rows", size.bmWidth, size.bmHeight));
        }
        pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2)); // Windows puts the blue first
        // An old icon without transparency has no alpha at all
        if pixels.chunks_exact(4).all(|p| p[3] == 0) {
            pixels.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_of_windows_has_a_symbol() {
        let windows = std::env::var("SystemRoot").unwrap();
        super::symbol_at(format!(r"{windows}\System32\notepad.exe")).unwrap();
    }
}
