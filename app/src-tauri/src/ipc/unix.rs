use super::{read_events, Reader, Writer};
use crate::{settings, state::Hub};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

pub fn socket_path() -> PathBuf {
    settings::settings_path().join("bridge.sock")
}

pub fn already_running() -> bool {
    UnixStream::connect(socket_path()).is_ok()
}

/// Bridge side. Returns (to_app, from_app).
pub fn connect() -> std::io::Result<(Writer, Reader)> {
    let to_app = UnixStream::connect(socket_path())?;
    let from_app = to_app.try_clone()?;
    Ok((Box::new(to_app), Box::new(from_app)))
}

/// For an AudioFocus that opens while this one closes: it finds nobody. The browsers look for it by themselves.
pub fn stop_listening() {
    let _ = std::fs::remove_file(socket_path());
}

/// App side: runs as long as the app.
pub fn listen(hub: Hub) {
    let path = socket_path();
    let _ = std::fs::create_dir_all(settings::settings_path());
    let _ = std::fs::remove_file(&path); // left over from a previous run
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(err) => {
            log!("can't open bridge socket: {err}");
            return;
        }
    };
    log!("bridge socket ready");

    for (connection, stream) in (0u64..).zip(listener.incoming().flatten()) {
        match stream.try_clone() {
            Ok(writer) => hub.clients.lock().unwrap().push(Box::new(writer)),
            Err(err) => log!("can't keep bridge for writing: {err}"),
        }
        let hub = hub.clone();
        std::thread::spawn(move || read_events(stream, &hub, connection));
    }
}