// Two named pipes per user: the bridge writes the browser's events in one and reads our commands from
// the other. Two, not one: on a plain (synchronous) pipe a read that waits would hold up every write.
use super::{read_events, Reader, Writer};
use crate::state::Hub;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_INBOUND, PIPE_ACCESS_OUTBOUND,
    SECURITY_IDENTIFICATION,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{HSTRING, PWSTR};

/// e.g. \\.\pipe\audiofocus-anna-events: one AudioFocus per user, like the socket in each user's folder on the Mac.
fn pipe_name(what: &str) -> String {
    let user = std::env::var("USERNAME").unwrap_or_default().replace('\\', "_");
    format!(r"\\.\pipe\audiofocus-{user}-{what}")
}

const EVENTS: &str = "events"; // bridge → app
const COMMANDS: &str = "commands"; // app → bridge

pub fn already_running() -> bool {
    crate::win::already_running()
}

/// Bridge side. Returns (to_app, from_app).
pub fn connect() -> std::io::Result<(Writer, Reader)> {
    let to_app = open_yours(OpenOptions::new().write(true), &pipe_name(EVENTS))?;
    let from_app = open_yours(OpenOptions::new().read(true), &pipe_name(COMMANDS))?;
    Ok((Box::new(to_app), Box::new(from_app)))
}

/// Only a pipe that your account made. Pipe names are the same for the whole computer: while AudioFocus
/// is closed, a program of another account can take ours and wait for the browsers.
fn open_yours(how: &mut OpenOptions, name: &str) -> std::io::Result<File> {
    // Identification: whoever made the pipe can see who we are, but not act as us
    let pipe = how.security_qos_flags(SECURITY_IDENTIFICATION.0).open(name)?;
    if owner(&pipe)? == your_id()? { Ok(pipe) } else { Err(std::io::ErrorKind::PermissionDenied.into()) }
}

/// The id of the account that made this pipe. Only an administrator can make it say someone else.
fn owner(pipe: &File) -> windows::core::Result<String> {
    let mut id = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default(); // `id` points inside it
    unsafe {
        GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut id),
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()?;
        let text = id_text(id);
        LocalFree(HLOCAL(descriptor.0));
        text
    }
}

/// App side: runs as long as the app. The two pipes don't need to be paired: we write to every bridge,
/// and each bridge says which browser it is on the events pipe.
pub fn listen(hub: Hub) {
    let commands_hub = hub.clone();
    std::thread::spawn(move || {
        accept(COMMANDS, PIPE_ACCESS_OUTBOUND, |pipe| commands_hub.clients.lock().unwrap().push(Box::new(pipe)));
    });
    let mut connection = 0u64;
    accept(EVENTS, PIPE_ACCESS_INBOUND, |pipe| {
        let hub = hub.clone();
        let id = connection;
        connection += 1;
        std::thread::spawn(move || read_events(pipe, &hub, id));
    });
}

/// How long we wait before trying again when a pipe can't be opened.
const TRY_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

/// Waits for one bridge after another on this pipe.
fn accept(what: &str, direction: FILE_FLAGS_AND_ATTRIBUTES, mut connected: impl FnMut(File)) {
    let only_you = match only_you() {
        Ok(only_you) => only_you,
        // Better no pipe than one that every account on this computer can open
        Err(err) => return log!("can't open bridge pipe {what}, no permissions for it: {err}"),
    };
    // The first one must be the first with this name: if another program already has it, Windows refuses
    let mut waiting = open(what, direction | FILE_FLAG_FIRST_PIPE_INSTANCE, only_you);
    log!("bridge pipe {what} ready");
    loop {
        // A bridge that came before this line is already connected: that's fine too
        let result = unsafe { ConnectNamedPipe(HANDLE(waiting.as_raw_handle()), None) };
        // The next one opens before this one can close, so the name is always ours
        let pipe = std::mem::replace(&mut waiting, open(what, direction, only_you));
        match result {
            Err(err) if err.code() != ERROR_PIPE_CONNECTED.to_hresult() => {
                log!("bridge pipe {what}: {err}");
                std::thread::sleep(TRY_AGAIN);
            }
            _ => connected(pipe),
        }
    }
}

/// Goes on trying until it works: the name may still be taken by an AudioFocus that is closing.
fn open(what: &str, mode: FILE_FLAGS_AND_ATTRIBUTES, only_you: PSECURITY_DESCRIPTOR) -> File {
    let name = HSTRING::from(pipe_name(what));
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: only_you.0,
        bInheritHandle: false.into(),
    };
    let mut last_error = None;
    loop {
        let handle = unsafe {
            CreateNamedPipeW(
                &name,
                mode,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                Some(&security),
            )
        };
        if !handle.is_invalid() {
            // From here the file owns the handle and closes it
            return unsafe { File::from_raw_handle(handle.0) };
        }
        let err = std::io::Error::last_os_error();
        // Once, not every second
        if last_error != err.raw_os_error() {
            log!("can't open bridge pipe {what}, trying again: {err}");
            last_error = err.raw_os_error();
        }
        std::thread::sleep(TRY_AGAIN);
    }
}

/// Full access for your account and for nobody else. Without this, Windows lets every account on the
/// computer read from the pipe. Never freed: the pipes need it as long as the app runs.
fn only_you() -> windows::core::Result<PSECURITY_DESCRIPTOR> {
    let you = your_id()?;
    // O: who made it, for `open_yours` (started as administrator, Windows would write "Administrators").
    // D:P: nothing inherited. A: allow. GA: everything
    let rule = HSTRING::from(format!("O:{you}D:P(A;;GA;;;{you})"));
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&rule, SDDL_REVISION_1, &mut descriptor, None)? };
    Ok(descriptor)
}

/// The id of your account, e.g. S-1-5-21-…-1001.
fn your_id() -> windows::core::Result<String> {
    let mut user = [0u64; 32]; // a TOKEN_USER and, after it, the id it points to
    let mut size = 0;
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        let asked =
            GetTokenInformation(token, TokenUser, Some(user.as_mut_ptr().cast()), size_of_val(&user) as u32, &mut size);
        let _ = CloseHandle(token);
        asked?;
        id_text((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// `id` must point to an account's id.
unsafe fn id_text(id: PSID) -> windows::core::Result<String> {
    let mut text = PWSTR::null();
    unsafe {
        ConvertSidToStringSidW(id, &mut text)?;
        let copy = text.display().to_string();
        LocalFree(HLOCAL(text.0.cast()));
        Ok(copy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::ERROR_PIPE_BUSY;

    #[test]
    fn the_bridge_opens_our_pipe() {
        let what = format!("test-{}", std::process::id());
        let _pipe = open(&what, PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, only_you().unwrap());
        open_yours(OpenOptions::new().write(true), &pipe_name(&what)).unwrap();
    }

    /// None if Windows keeps it busy: its own pipes have few places, and one we just left takes a moment to be free.
    fn unless_busy<T>(open: impl Fn() -> std::io::Result<T>) -> Option<std::io::Result<T>> {
        for _ in 0..50 {
            match open() {
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                done => return Some(done),
            }
        }
        None
    }

    #[test]
    fn only_a_busy_pipe_is_tried_again() {
        let what = format!("test-busy-{}", std::process::id());
        let connect = || OpenOptions::new().write(true).open(pipe_name(&what));
        let missing = unless_busy(connect).unwrap().unwrap_err();
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound, "any other error comes back at once");

        let _pipe = open(&what, PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, only_you().unwrap());
        let _first = connect().unwrap();
        assert_eq!(connect().unwrap_err().raw_os_error(), Some(ERROR_PIPE_BUSY.0 as i32), "it has one place, and it's taken");
        assert!(unless_busy(connect).is_none(), "nobody frees it");

        let free_it = std::thread::spawn({
            let what = what.clone();
            move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                open(&what, PIPE_ACCESS_INBOUND, only_you().unwrap())
            }
        });
        assert!(unless_busy(connect).unwrap().is_ok(), "there is a second place after a moment");
        free_it.join().unwrap();
    }

    /// Pipes of Windows itself stand in for those of another account: everyone can open them, you didn't make them.
    #[test]
    fn the_bridge_refuses_a_pipe_of_another_account() {
        let mut tried = 0;
        for name in ["wkssvc", "srvsvc", "lsass", "eventlog"].map(|name| format!(r"\\.\pipe\{name}")) {
            let Some(Ok(pipe)) = unless_busy(|| OpenOptions::new().read(true).open(&name)) else { continue };
            println!("{name}: made by {:?}, you are {:?}", owner(&pipe), your_id());
            drop(pipe);
            let Some(answer) = unless_busy(|| open_yours(OpenOptions::new().read(true), &name)) else { continue };
            let refused = answer.unwrap_err();
            assert_eq!(refused.to_string(), std::io::Error::from(std::io::ErrorKind::PermissionDenied).to_string());
            tried += 1;
        }
        assert!(tried > 0, "no pipe of Windows could be opened");
    }
}
