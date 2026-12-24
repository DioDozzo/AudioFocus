// The log on disk: the installed app has no terminal to write to. "Show log" in the settings opens its
// folder, so you can attach it to an email.
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const LOG_MAX: u64 = 1_000_000;
const NAME: &str = "log.txt";

struct Log {
    dir: PathBuf,
    file: File,
    size: u64,
}

/// None in the tests and in the bridges: they write no log.
static LOG: Mutex<Option<Log>> = Mutex::new(None);

impl Log {
    fn open(dir: PathBuf) -> std::io::Result<Log> {
        std::fs::create_dir_all(&dir)?;
        let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(NAME))?;
        let size = file.metadata()?.len();
        Ok(Log { dir, file, size })
    }

    /// When the file gets long it becomes log-old.txt and a new one starts.
    fn write(&mut self, line: &str, max: u64) -> std::io::Result<()> {
        if self.size > max {
            std::fs::rename(self.dir.join(NAME), self.dir.join("log-old.txt"))?;
            *self = Log::open(self.dir.clone())?;
        }
        let end = if cfg!(windows) { "\r\n" } else { "\n" };
        self.size += (line.len() + end.len()) as u64;
        self.file.write_all(format!("{line}{end}").as_bytes())
    }
}

/// On the Mac the folder where apps keep their logs, on Windows %APPDATA%\AudioFocus.
fn dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    return dirs::home_dir().unwrap_or_default().join("Library/Logs/AudioFocus");
    #[cfg(not(target_os = "macos"))]
    crate::settings::settings_path()
}

pub fn path() -> PathBuf {
    dir().join(NAME)
}

pub fn start() {
    *LOG.lock().unwrap() = Log::open(dir()).inspect_err(|e| eprintln!("[AudioFocus] no log: {e}")).ok();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        line(&format!("[AudioFocus] CRASH {panic}"));
        before(panic);
    }));
    log!(
        "--- AudioFocus {} starts. {}, web view {}",
        env!("CARGO_PKG_VERSION"),
        system(),
        tauri::webview_version().unwrap_or_else(|e| format!("missing: {e}")),
    );
}

pub fn line(line: &str) {
    if let Ok(mut log) = LOG.lock()
        && let Some(log) = log.as_mut()
    {
        let _ = log.write(&without_home(line, dirs::home_dir().as_deref()), LOG_MAX);
    }
}

/// Your folder has the name of your user in it: the log says "~".
fn without_home(line: &str, home: Option<&Path>) -> String {
    let Some(home) = home.and_then(Path::to_str).filter(|home| home.len() > 1) else { return line.to_string() };
    // {:?} writes every \ of Windows twice
    line.replace(home, "~").replace(&home.replace('\\', r"\\"), "~")
}

/// The system of this computer and its version, e.g. "macOS 27.2.0".
pub fn system() -> &'static str {
    static SYSTEM: OnceLock<String> = OnceLock::new();
    SYSTEM.get_or_init(|| {
        #[cfg(target_os = "macos")]
        return format!("macOS {}", macos_version());
        #[cfg(windows)]
        return crate::win::version();
        #[cfg(not(any(target_os = "macos", windows)))]
        std::env::consts::OS.to_string()
    })
}

#[cfg(target_os = "macos")]
pub fn macos_version() -> String {
    std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_of_your_user_stays_out() {
        let mac = Some(Path::new("/Users/anna"));
        assert_eq!(without_home("bridge: /Users/anna/Library/x.json", mac), "bridge: ~/Library/x.json");
        assert_eq!(without_home(r#"run "C:\\Users\\anna\\x""#, Some(Path::new(r"C:\Users\anna"))), r#"run "~\\x""#);
        assert_eq!(without_home("a/b", Some(Path::new("/"))), "a/b");
        assert_eq!(without_home("a/b", None), "a/b");
    }

    #[test]
    fn a_long_log_becomes_the_old_one() {
        let dir = std::env::temp_dir().join(format!("audiofocus-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut log = Log::open(dir.clone()).unwrap();
        for text in ["one", "two", "three"] {
            log.write(text, 5).unwrap(); // "one" and "two" fill it
        }
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap().replace("\r\n", "\n");
        assert_eq!(read("log-old.txt"), "one\ntwo\n");
        assert_eq!(read("log.txt"), "three\n");
        // The next AudioFocus goes on in the same file
        Log::open(dir.clone()).unwrap().write("four", 100).unwrap();
        assert_eq!(read("log.txt"), "three\nfour\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
