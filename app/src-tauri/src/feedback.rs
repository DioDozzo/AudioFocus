// "Feedback": an email to us, already with the versions in it, and the log to attach to it. AudioFocus only
// opens your email program: you read the email and send it yourself. The texts are in strings.ts.
use crate::log_file;

pub const ADDRESS: &str = "feedback@tinaz.space";

/// Where the log is, as you would type it: without the name of your user.
pub const LOG: &str = if cfg!(windows) { r"%APPDATA%\AudioFocus\log.txt" } else { "~/Library/Logs/AudioFocus/log.txt" };

/// An error if no program opens it.
#[tauri::command]
pub async fn write_email(subject: String, body: String) -> Result<(), String> {
    let email = mailto(&subject, &body);
    // Not on the main thread: the email program may take a moment
    let opened = tauri::async_runtime::spawn_blocking(move || open(&email)).await.map_err(|e| e.to_string())?;
    log!("feedback: {}", if opened { "email opened" } else { "no program opens an email" });
    if opened { Ok(()) } else { Err("no email program".into()) }
}

/// Opens the folder of the log, with the log selected.
#[tauri::command]
pub fn show_log() -> Result<(), String> {
    let path = log_file::path();
    #[cfg(not(windows))]
    let started = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(windows)]
    let started = {
        use std::os::windows::process::CommandExt;
        // explorer wants the quotes only around the path
        std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn()
    };
    started.map(|_| ()).map_err(|e| e.to_string())
}

fn mailto(subject: &str, body: &str) -> String {
    // In an email a new line is always these two characters
    let body = body.replace("\r\n", "\n").replace('\n', "\r\n");
    format!("mailto:{ADDRESS}?subject={}&body={}", encoded(subject), encoded(&body))
}

fn encoded(text: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    text.bytes().map(|b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// False if no program opens this kind of address.
#[cfg(not(windows))]
fn open(address: &str) -> bool {
    std::process::Command::new("open").arg(address).output().is_ok_and(|out| out.status.success())
}

#[cfg(windows)]
fn open(address: &str) -> bool {
    crate::win::open(address)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_email_keeps_every_letter() {
        assert_eq!(
            super::mailto("Problem with AudioFocus 0.3.0", "What \"happened\"?\n\nA & B, 50% più"),
            "mailto:feedback@tinaz.space?subject=Problem%20with%20AudioFocus%200.3.0\
             &body=What%20%22happened%22%3F%0D%0A%0D%0AA%20%26%20B%2C%2050%25%20pi%C3%B9"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn says_when_no_program_opens_it() {
        assert!(!super::open("audiofocus-nobody-opens-this:x"));
    }
}
