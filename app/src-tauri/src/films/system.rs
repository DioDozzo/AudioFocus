// macOS's own play and pause (MediaRemote). macOS answers only its own programs, so Apple's /usr/bin/perl
// loads our small library (system.m) and runs the command: a way around that Apple may close with an
// update. Then `Film::pause` notices it and logs it.
use crate::applescript::{ANSWER_WITHIN, run_within};
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Instant;

static LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/system.dylib"));

/// Loads the library and calls it: what to do comes from AF_COMMAND and AF_ONLY.
const PERL: &str = r#"
use DynaLoader;
my $lib = DynaLoader::dl_load_file($ARGV[0], 0) or die DynaLoader::dl_error();
my $call = DynaLoader::dl_find_symbol($lib, "af_system_command") or die DynaLoader::dl_error();
DynaLoader::dl_install_xsub("main::command", $call);
command();
"#;

/// The library on disk, next to the settings, written once each time AudioFocus starts.
fn library() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let dir = crate::settings::settings_path();
        let path = dir.join("system-pause.dylib");
        let written = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, LIBRARY));
        match written {
            Ok(()) => Some(path),
            Err(e) => {
                log!("system pause: can't write {}: {e}", path.display());
                None
            }
        }
    })
    .as_ref()
}

/// "pause" or "play", only if `app` is the last player: the command would go to the last player,
/// whatever app we name. True if it was sent.
pub fn command(app: &str, what: &str) -> bool {
    let Some(library) = library() else { return false };
    let started = Instant::now();
    let mut perl = Command::new("/usr/bin/perl");
    perl.arg("-e").arg(PERL).arg(library).env("AF_COMMAND", what).env("AF_ONLY", app);
    let output = run_within(perl, ANSWER_WITHIN);
    let took = started.elapsed();
    let Some(output) = output else {
        log!("{app}: system {what}: no answer after {took:.1?}, given up");
        return false;
    };
    let answer = String::from_utf8_lossy(&output.stdout).trim().to_string();
    match answer.strip_prefix("not ") {
        _ if answer == "sent" => {
            log!("{app}: system {what} ({took:.1?})");
            true
        }
        Some(last) => {
            let last = if last.is_empty() { "no app" } else { last };
            log!("{app}: the last player is {last}, so no system {what}: it would get it");
            false
        }
        None => {
            log!("{app}: system {what} failed after {took:.1?}: {answer} {}", String::from_utf8_lossy(&output.stderr).trim());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// macOS still answers this way: run with `cargo test -- --ignored --nocapture`. Sends nothing.
    #[test]
    #[ignore]
    fn macos_answers_who_the_last_player_is() {
        let mut perl = Command::new("/usr/bin/perl");
        perl.arg("-e").arg(PERL).arg(library().unwrap()).env("AF_COMMAND", "last");
        let out = run_within(perl, ANSWER_WITHIN).expect("an answer");
        let answer = String::from_utf8_lossy(&out.stdout);
        println!("{answer}{}", String::from_utf8_lossy(&out.stderr));
        assert!(answer.starts_with("last "), "{answer}");
    }

    #[test]
    fn the_library_is_built_in() {
        assert!(LIBRARY.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]), "a 64-bit Mach-O file");
    }
}
