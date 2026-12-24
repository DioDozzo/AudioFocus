// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // First argument: Firefox passes our registration file, Arc/Chrome the extension's address.
    let started_by_browser = std::env::args().nth(1).is_some_and(|arg| {
        arg.ends_with("audiofocus.json") || arg.starts_with("chrome-extension://")
    });
    if started_by_browser {
        app_lib::bridge::run();
        return;
    }
    app_lib::run()
}