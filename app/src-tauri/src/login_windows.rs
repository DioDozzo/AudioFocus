// Opening AudioFocus when you log in to Windows. Windows keeps two lists for you: the programs to open ("Run"),
// and those of them you switched off in its Settings or in the Task Manager. We read both every time, so what
// we show is what will happen.
// The uninstaller of Tauri takes us out of the first list, also when it only makes room for a newer version:
// settings.json remembers your choice, and `keep` puts it back.

/// Our name in both lists. The uninstaller looks for this one.
#[cfg(windows)]
const NAME: windows::core::PCWSTR = windows::core::w!("AudioFocus");
#[cfg(windows)]
const RUN: windows::core::PCWSTR = windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
#[cfg(windows)]
const SWITCHED_OFF: windows::core::PCWSTR = windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");

/// What Windows runs: with quotes, because the folder may have spaces.
fn command(program: &str) -> String {
    format!("\"{program}\"")
}

/// `switched_off`: what the second list says about us. An odd first byte means off; nothing means on.
fn opens(run: Option<&str>, switched_off: Option<&[u8]>, program: &str) -> bool {
    run.is_some_and(|run| run.eq_ignore_ascii_case(&command(program)))
        && !switched_off.and_then(|bytes| bytes.first()).is_some_and(|first| first % 2 == 1)
}

/// When AudioFocus starts: what to write in the first list, if it isn't as you chose. You switched it on and it is
/// gone (a new version was installed), or it still opens a program that was moved.
fn to_repair(run: Option<&str>, chosen: bool, program: &str) -> Option<String> {
    let right = command(program);
    match run {
        Some(run) => (!run.eq_ignore_ascii_case(&right)).then_some(right),
        None => chosen.then_some(right),
    }
}

#[cfg(windows)]
fn program() -> Result<String, String> {
    if cfg!(dev) {
        return Err("Only the installed AudioFocus can open at login, not this test version.".into());
    }
    std::env::current_exe().map(|path| path.to_string_lossy().into_owned()).map_err(|e| e.to_string())
}

#[cfg(windows)]
pub fn opens_at_login() -> bool {
    use crate::win::{your_bytes, your_text};
    program().is_ok_and(|program| opens(your_text(RUN, NAME).as_deref(), your_bytes(SWITCHED_OFF, NAME).as_deref(), &program))
}

#[cfg(windows)]
pub fn set(on: bool) -> Result<(), String> {
    use crate::win::{forget, write_text};
    let program = program()?;
    let result = if on {
        // You want it now, also if you had switched it off in Windows
        write_text(RUN, NAME, command(&program).as_ref()).and_then(|()| forget(SWITCHED_OFF, NAME))
    } else {
        forget(RUN, NAME)
    };
    if result.is_ok() && opens_at_login() == on {
        return Ok(());
    }
    log!("open at login = {on}: Windows didn't take it: {result:?}");
    Err("Windows didn't change it: try in Settings → Apps → Startup.".into())
}

/// At every start. Doesn't touch what you switched off in Windows.
#[cfg(windows)]
pub fn keep(chosen: bool) {
    let Ok(program) = program() else { return };
    if let Some(right) = to_repair(crate::win::your_text(RUN, NAME).as_deref(), chosen, &program) {
        log!("open at login: written again: {:?}", crate::win::write_text(RUN, NAME, right.as_ref()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: &str = r"C:\Users\anna maria\AppData\Local\AudioFocus\AudioFocus.exe";
    const OURS: &str = r#""C:\Users\anna maria\AppData\Local\AudioFocus\AudioFocus.exe""#;

    #[test]
    fn on_only_if_windows_will_open_it() {
        assert_eq!(command(HERE), OURS);
        assert!(!opens(None, None, HERE), "never switched on");
        assert!(opens(Some(OURS), None, HERE));
        assert!(opens(Some(&OURS.to_lowercase()), None, HERE), "Windows doesn't look at capital letters");
        assert!(!opens(Some(r#""D:\old\AudioFocus.exe""#), None, HERE), "another copy");
    }

    #[test]
    fn follows_the_switch_of_windows() {
        assert!(opens(Some(OURS), Some(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), HERE));
        assert!(!opens(Some(OURS), Some(&[3, 0, 0, 0, 0x10, 0x5f, 0x3a, 0x8c, 0x7d, 0x4e, 0xdb, 1]), HERE), "off, with the time you did it");
        assert!(opens(Some(OURS), Some(&[]), HERE));
    }

    #[test]
    fn a_new_version_keeps_your_choice() {
        assert_eq!(to_repair(None, true, HERE), Some(OURS.into()), "the uninstaller took it away");
        assert_eq!(to_repair(None, false, HERE), None);
        assert_eq!(to_repair(Some(OURS), true, HERE), None);
        assert_eq!(to_repair(Some(r#""D:\old\AudioFocus.exe""#), true, HERE), Some(OURS.into()));
    }
}
