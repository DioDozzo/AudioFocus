// AppleScript, for the apps AudioFocus pauses and plays: music and films.
use std::collections::HashMap;
use std::process::{Command, Output, Stdio};
use crate::consent;
use crate::state::Told;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub use crate::state::ANSWER_WITHIN;

/// Runs an AppleScript, and gives up after `limit`. AppleScript's own "with timeout" doesn't help: with
/// an app that doesn't answer it still took 123 s (measured on 19 Dec). None if it didn't end in time.
pub fn osascript(script: &str, limit: Duration) -> Option<Output> {
    let mut command = Command::new("osascript");
    command.arg("-e").arg(script);
    run_within(command, limit)
}

/// Tells an app to do something.
pub fn tell(app: &str, command: &str, limit: Duration) -> Told {
    if let Err(told) = consent::before_command(consent::check(app), || consent::ask(app)) {
        if told == Told::Failed {
            log!("{app}: {command}: macOS doesn't let AudioFocus control it, you said no");
        }
        return told;
    }
    let started = Instant::now();
    let output = osascript(&format!("tell application id \"{app}\" to {command}"), limit);
    let took = started.elapsed();
    match &output {
        Some(out) if out.status.success() => log!("{app}: {command} ({took:.1?})"),
        Some(out) => log!("{app}: {command} failed after {took:.1?}: {}", String::from_utf8_lossy(&out.stderr).trim()),
        None => log!("{app}: {command}: no answer after {took:.1?}, given up"),
    }
    ran(output)
}

/// An app is asked every second or two whether it plays. True if `why` it doesn't answer isn't what it was the
/// last time; `why` is None when it answers.
fn is_new(last: &mut HashMap<String, String>, app: &str, why: Option<&str>) -> bool {
    let before = match why {
        Some(why) => last.insert(app.to_string(), why.to_string()),
        None => last.remove(app),
    };
    why.is_some() && before.as_deref() != why
}

/// Writes in the log why an app doesn't answer, only when that changes.
pub fn log_no_answer(app: &str, why: Option<&str>) {
    static LAST: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
    if is_new(&mut LAST.lock().unwrap(), app, why) {
        log!("{app} doesn't say whether it plays: {}", why.unwrap_or_default());
    }
}

pub fn ran(output: Option<Output>) -> Told {
    match output {
        Some(out) if out.status.success() => Told::Done,
        Some(_) => Told::Failed,
        None => Told::NoAnswer,
    }
}

/// Runs a program and gives up after `limit`: None if it didn't end in time.
pub fn run_within(mut command: Command, limit: Duration) -> Option<Output> {
    let mut child = match command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(e) => {
            log!("{command:?}: {e}");
            return None;
        }
    };
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_reason_is_written_only_once() {
        let mut last = HashMap::new();
        let mut new = |why| is_new(&mut last, "com.example.player", why);
        assert!(new(Some("not allowed")));
        assert!(!new(Some("not allowed")), "asked every second");
        assert!(new(Some("AppleEvent timed out")));
        assert!(!new(None), "it answered: nothing to write");
        assert!(new(Some("AppleEvent timed out")), "again, after it had answered");
    }
}
