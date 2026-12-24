// The bridge each browser starts. It talks to the extension through stdin/stdout (so never print
// anything else there): every message is a 4-byte length (native byte order) followed by JSON.
use std::io::{self, Read, Write};

/// None when the browser closes the connection.
fn read_message(input: &mut impl Read) -> Option<String> {
    let mut len = [0u8; 4];
    input.read_exact(&mut len).ok()?;
    let mut buf = vec![0u8; u32::from_ne_bytes(len) as usize];
    input.read_exact(&mut buf).ok()?;
    String::from_utf8(buf).ok()
}

fn write_message(output: &mut impl Write, json: &str) -> io::Result<()> {
    output.write_all(&(json.len() as u32).to_ne_bytes())?;
    output.write_all(json.as_bytes())?;
    output.flush()
}

/// How often we look for AudioFocus while it is closed.
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

/// Lives as long as the browser, not as AudioFocus: only the extension can start us, and it would do
/// it again only at the next video.
pub fn run() {
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Link {
        /// None while AudioFocus is closed
        to_app: Option<crate::ipc::Writer>,
        /// What the extension says about itself, for an AudioFocus that opens later
        hello: Option<String>,
    }
    let link = Arc::new(Mutex::new(Link::default()));

    let shared = Arc::clone(&link);
    std::thread::spawn(move || {
        let mut connected_before = false;
        let mut said_closed = false;
        loop {
            if let Ok((mut to_app, from_app)) = crate::ipc::connect() {
                let mut link = shared.lock().unwrap();
                let _ = writeln!(to_app, r#"{{"event":"bridge.hello","browser":{:?}}}"#, browser_name());
                if let Some(hello) = &link.hello {
                    let _ = writeln!(to_app, "{hello}");
                }
                link.to_app = Some(to_app);
                drop(link);
                if connected_before {
                    // This AudioFocus doesn't know what the last one paused
                    to_extension(r#"{"type":"forgetVideo"}"#);
                }
                connected_before = true;
                for line in io::BufRead::lines(io::BufReader::new(from_app)).map_while(Result::ok) {
                    to_extension(&line);
                }
                shared.lock().unwrap().to_app = None;
                said_closed = false;
            }
            if !said_closed {
                // AudioFocus itself says if it's on, as soon as we connect
                to_extension(r#"{"type":"enabled","on":false}"#);
                said_closed = true;
            }
            std::thread::sleep(LOOK_AGAIN);
        }
    });

    let mut stdin = io::stdin().lock();
    while let Some(message) = read_message(&mut stdin) {
        let mut link = link.lock().unwrap();
        if message.contains("\"browser.hello\"") {
            link.hello = Some(message.clone());
        }
        // With AudioFocus closed it gets lost: later it would be old news
        if let Some(to_app) = &mut link.to_app {
            let _ = writeln!(to_app, "{message}");
        }
    }
}

fn to_extension(json: &str) {
    if write_message(&mut io::stdout().lock(), json).is_err() {
        std::process::exit(0); // the browser is gone
    }
}

/// The browser that started this bridge: our parent program, e.g. "Arc" or "firefox".
#[cfg(unix)]
fn browser_name() -> String {
    let parent = std::os::unix::process::parent_id().to_string();
    let path = std::process::Command::new("ps")
        .args(["-o", "comm=", "-p", &parent])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let name = path.rsplit('/').next().unwrap_or("Browser");
    let mut letters = name.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(), // firefox → Firefox
        None => "Browser".into(),
    }
}

/// The browser that started this bridge: the first program above us that isn't a command line. Chrome and
/// Edge start us through cmd.exe, Firefox directly.
#[cfg(windows)]
fn browser_name() -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    // Every program running now: (its parent, its file name)
    let mut programs = std::collections::HashMap::new();
    unsafe {
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut found = Process32FirstW(snapshot, &mut entry);
            while found.is_ok() {
                let end = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                let file = String::from_utf16_lossy(&entry.szExeFile[..end]);
                programs.insert(entry.th32ProcessID, (entry.th32ParentProcessID, file));
                found = Process32NextW(snapshot, &mut entry);
            }
            let _ = CloseHandle(snapshot);
        }
    }
    let mut pid = std::process::id();
    for _ in 0..4 {
        let Some((parent, _)) = programs.get(&pid) else { break };
        pid = *parent;
        let Some((_, file)) = programs.get(&pid) else { break };
        let file = file.to_lowercase();
        if file != "cmd.exe" && file != "conhost.exe" {
            return windows_browser(&file);
        }
    }
    "Browser".into()
}

/// The names the settings window knows, with their logo.
#[cfg(any(windows, test))]
fn windows_browser(file: &str) -> String {
    match file {
        "firefox.exe" => "Firefox".into(),
        "chrome.exe" => "Google Chrome".into(),
        "msedge.exe" => "Microsoft Edge".into(),
        _ => {
            let name = file.strip_suffix(".exe").unwrap_or(file);
            let mut letters = name.chars();
            match letters.next() {
                Some(first) => first.to_uppercase().chain(letters).collect(),
                None => "Browser".into(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_browsers_get_the_names_the_window_knows() {
        assert_eq!(super::windows_browser("firefox.exe"), "Firefox");
        assert_eq!(super::windows_browser("chrome.exe"), "Google Chrome");
        assert_eq!(super::windows_browser("msedge.exe"), "Microsoft Edge");
        assert_eq!(super::windows_browser("brave.exe"), "Brave");
    }
}
