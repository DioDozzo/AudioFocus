// The rules of the volumes on Windows: who is right when the volume Windows has for an app isn't the one we
// know, and when an app is muted. Windows keeps the volumes, one for each output: we follow what you do in
// its mixer, and bring your volume along to a new output.
use crate::settings::AppVolume;
use std::time::{Duration, Instant};

/// The mixer of Windows shows whole percents.
pub fn same(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.005
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decision {
    Nothing,
    /// Tell Windows
    Set(f32),
    /// Windows is right: remember this one
    Remember(f32),
}

/// `before`: what this session of the app had the last time we looked, None if it's new. `saved`: the
/// volume we remember for the app, None if you never chose one. `trusted`: see `trusts_windows`.
pub fn decide(trusted: bool, before: Option<f32>, windows: f32, saved: Option<f32>) -> Decision {
    match before {
        Some(before) if same(before, windows) => Decision::Nothing,
        Some(_) => Decision::Remember(windows), // you moved it in the mixer
        // You may have used the mixer while AudioFocus was closed
        None if trusted && !same(windows, saved.unwrap_or(1.0)) => Decision::Remember(windows),
        None if trusted => Decision::Nothing,
        // The app opened again, or plays on another output
        None => match saved {
            Some(saved) if !same(saved, windows) => Decision::Set(saved),
            None if !same(windows, 1.0) => Decision::Remember(windows),
            _ => Decision::Nothing,
        },
    }
}

/// Whether giving an app this volume also makes it heard again, if you muted it in the mixer of Windows: only if
/// you moved its slider, not when we bring your volume back.
pub fn unmutes(muted: bool, volume: f32, you_moved_it: bool) -> bool {
    muted && you_moved_it && volume > 0.0
}

/// AudioFocus has just opened, and Windows has another volume than ours for an app on this output: you used the
/// mixer in the meantime. Not on an output that never had your volume: that one gets it.
pub fn trusts_windows(at_start: bool, saved: Option<&AppVolume>, output: &str) -> bool {
    at_start && saved.is_none_or(|saved| saved.outputs.iter().any(|known| known == output))
}

/// The volume Windows has for an app on this output: if it's yours, remember that this output has it.
/// Returns true if we didn't know.
pub fn seen(volumes: &mut [AppVolume], id: &str, output: &str, windows: f32) -> bool {
    let Some(saved) = volumes.iter_mut().find(|saved| saved.id == id) else { return false };
    if !same(saved.volume, windows) || saved.outputs.iter().any(|known| known == output) {
        return false;
    }
    saved.outputs.push(output.into());
    true
}

/// Your volume for an app from now on. Also 100%: without it, a lower one that Windows kept for another output
/// would look like your choice.
pub fn remember(volumes: &mut Vec<AppVolume>, id: &str, name: &str, volume: f32) {
    match volumes.iter_mut().find(|saved| saved.id == id) {
        Some(saved) if saved.volume == volume => {}
        Some(saved) => {
            saved.volume = volume;
            saved.outputs.clear(); // they have the one of before
        }
        None => volumes.push(AppVolume { id: id.into(), name: name.into(), volume, outputs: Vec::new() }),
    }
}

/// "Fade in when music resumes" takes this long. The same as on macOS.
pub const FADE: Duration = Duration::from_millis(1500);

/// The volume of an app this long after its music resumed: from silence back to `full`. None once it's over.
pub fn fading(full: f32, since: Duration) -> Option<f32> {
    (since < FADE).then(|| full * since.as_secs_f32() / FADE.as_secs_f32())
}

/// A fade in stopped before its end, with AudioFocus or the app closed: Windows still has the low volume of that
/// moment. If it has more than yours, you moved it in the meantime.
pub fn was_cut_short(windows: f32, full: f32) -> bool {
    windows < full && !same(windows, full)
}

/// Which of the open sounds, each with its app and volume, get `full` back: the fade had lowered the app on every
/// output. None if the app isn't open.
pub fn to_bring_back<'a>(sounds: impl Iterator<Item = (&'a str, f32)>, app: &str, full: f32) -> Option<Vec<usize>> {
    let of_app: Vec<_> = sounds.enumerate().filter(|(_, (id, _))| *id == app).collect();
    let low = |sounds: Vec<(usize, (&str, f32))>| sounds.into_iter().filter(|(_, (_, now))| was_cut_short(*now, full)).map(|(i, _)| i).collect();
    (!of_app.is_empty()).then(|| low(of_app))
}

/// Quiet moments of a song or a film are shorter. The same as on macOS.
const MUTED_AFTER: Duration = Duration::from_secs(2);

/// What we hear of an app now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Heard {
    Sound,
    /// It plays, but without any sound: muted with its own button. Just after a pause it's the same
    Zeros,
    /// Muted in the mixer of Windows
    MutedInMixer,
    /// It isn't playing, or you put its volume at 0%, which doesn't mean you muted it
    CantTell,
}

/// How long an app has been without sound.
#[derive(Default)]
pub struct Silence {
    since: Option<Instant>,
    told: bool,
}

impl Silence {
    /// Returns what to write in the log, if it changed.
    pub fn hear(&mut self, heard: Heard, now: Instant) -> Option<&'static str> {
        match heard {
            Heard::CantTell => *self = Self::default(),
            Heard::Sound => {
                self.since = None;
                return std::mem::take(&mut self.told).then_some("you can hear it again");
            }
            Heard::Zeros | Heard::MutedInMixer => {
                let since = *self.since.get_or_insert(now);
                let in_mixer = heard == Heard::MutedInMixer;
                if !self.told && (in_mixer || now - since >= MUTED_AFTER) {
                    self.told = true;
                    return Some(if in_mixer { "muted in the mixer of Windows" } else { "muted or just paused: it plays without any sound" });
                }
            }
        }
        None
    }

    pub fn lasts(&self, now: Instant) -> Duration {
        self.since.map_or(Duration::ZERO, |since| now - since)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn a_fade_goes_from_silence_up_to_your_volume_and_never_above() {
        assert_eq!(fading(0.4, Duration::ZERO), Some(0.0));
        let steps: Vec<f32> = (0..15).map(|i| fading(0.4, Duration::from_millis(100 * i)).unwrap()).collect();
        assert!(steps.windows(2).all(|two| two[0] < two[1]) && steps[14] < 0.4, "{steps:?}");
        assert_eq!(fading(0.4, FADE), None, "over: your volume, exactly");
    }

    #[test]
    fn a_fade_cut_short_gives_your_volume_back_unless_you_raised_it() {
        assert!(was_cut_short(0.0, 0.4) && was_cut_short(0.25, 0.4));
        assert!(!was_cut_short(0.4, 0.4) && !was_cut_short(0.7, 0.4));
    }

    #[test]
    fn a_fade_cut_short_gives_your_volume_back_on_every_output() {
        let sounds = [("spotify.exe", 0.1), ("game.exe", 0.1), ("spotify.exe", 0.0), ("spotify.exe", 0.4)];
        assert_eq!(to_bring_back(sounds.into_iter(), "spotify.exe", 0.4), Some(vec![0, 2]));
        assert_eq!(to_bring_back(sounds.into_iter(), "applemusic.exe", 0.4), None, "not open: later");
    }

    #[test]
    fn an_app_is_muted_after_two_seconds_without_sound() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut app = Silence::default();
        assert_eq!(app.hear(Heard::Sound, at(0)), None);
        assert_eq!(app.hear(Heard::Zeros, at(100)), None);
        assert_eq!(app.hear(Heard::Sound, at(1500)), None, "a quiet moment");
        assert_eq!(app.hear(Heard::Zeros, at(1600)), None);
        assert!(app.hear(Heard::Zeros, at(3600)).is_some_and(|line| line.starts_with("muted")));
        assert_eq!(app.hear(Heard::Zeros, at(3700)), None, "told once");
        assert_eq!(app.lasts(at(4600)), Duration::from_secs(3));
        assert!(app.hear(Heard::Sound, at(4700)).is_some());
        assert_eq!(app.lasts(at(4800)), Duration::ZERO);
    }

    #[test]
    fn the_mixer_mutes_at_once_and_your_zero_percent_does_not() {
        let now = Instant::now();
        let mut app = Silence::default();
        assert!(app.hear(Heard::MutedInMixer, now).is_some());
        assert_eq!(app.hear(Heard::CantTell, now), None);
        assert_eq!(app.lasts(now + Duration::from_secs(9)), Duration::ZERO);
    }

    #[test]
    fn the_mixer_of_windows_is_followed() {
        assert_eq!(decide(false, Some(0.3), 0.3, Some(0.3)), Decision::Nothing);
        assert_eq!(decide(false, Some(0.3), 0.8, Some(0.3)), Decision::Remember(0.8));
        assert_eq!(decide(false, Some(0.3), 1.0, Some(0.3)), Decision::Remember(1.0));
        // Your slider has moved and Windows doesn't know yet: that isn't the mixer
        assert_eq!(decide(false, Some(1.0), 1.0, Some(0.3)), Decision::Nothing);
    }

    #[test]
    fn at_start_windows_is_right() {
        assert_eq!(decide(true, None, 0.8, Some(0.3)), Decision::Remember(0.8));
        assert_eq!(decide(true, None, 0.4, None), Decision::Remember(0.4));
        assert_eq!(decide(true, None, 0.3, Some(0.3)), Decision::Nothing);
        assert_eq!(decide(true, None, 1.0, None), Decision::Nothing);
    }

    #[test]
    fn an_app_that_opens_or_changes_output_keeps_your_volume() {
        assert_eq!(decide(false, None, 1.0, Some(0.3)), Decision::Set(0.3), "new headphones");
        assert_eq!(decide(false, None, 0.3, Some(0.3)), Decision::Nothing, "Windows remembered it");
        assert_eq!(decide(false, None, 0.4, None), Decision::Remember(0.4), "lowered in the mixer long ago");
        assert_eq!(decide(false, None, 0.4, Some(1.0)), Decision::Set(1.0), "raised here while it was closed");
    }

    #[test]
    fn only_your_slider_makes_a_muted_app_heard_again() {
        assert!(unmutes(true, 0.3, true));
        assert!(!unmutes(true, 0.3, false), "your volume on another output");
        assert!(!unmutes(true, 0.0, true));
        assert!(!unmutes(false, 0.3, true), "it isn't muted");
    }

    /// Windows, with its volume for each output, and AudioFocus with yours.
    #[derive(Default)]
    struct Pc {
        windows: HashMap<&'static str, f32>,
        saved: Vec<AppVolume>,
    }

    impl Pc {
        fn yours(&self) -> Option<f32> {
            self.saved.first().map(|saved| saved.volume)
        }

        /// Spotify starts to play on an output. Returns its volume there.
        fn plays_on(&mut self, output: &'static str, at_start: bool) -> f32 {
            let there = self.windows.entry(output).or_insert(1.0);
            let trusted = trusts_windows(at_start, self.saved.first(), output);
            match decide(trusted, None, *there, self.saved.first().map(|saved| saved.volume)) {
                Decision::Nothing => {}
                Decision::Set(volume) => *there = volume,
                Decision::Remember(volume) => remember(&mut self.saved, "spotify.exe", "Spotify", volume),
            }
            seen(&mut self.saved, "spotify.exe", output, *there);
            *there
        }

        /// You move its slider while it plays on this output, or on none.
        fn slider(&mut self, output: Option<&'static str>, volume: f32) {
            remember(&mut self.saved, "spotify.exe", "Spotify", volume);
            if let Some(output) = output {
                self.windows.insert(output, volume);
                seen(&mut self.saved, "spotify.exe", output, volume);
            }
        }
    }

    #[test]
    fn a_volume_you_put_back_to_100_stays_there_on_every_output() {
        let mut pc = Pc::default();
        pc.plays_on("headphones", false);
        assert_eq!(pc.yours(), None, "you never chose one");
        pc.slider(Some("headphones"), 0.3);
        assert_eq!(pc.plays_on("speakers", false), 0.3);
        pc.slider(Some("speakers"), 1.0);
        assert_eq!(pc.plays_on("headphones", false), 1.0, "Windows still had 30% for them");
        assert_eq!(pc.yours(), Some(1.0));
    }

    #[test]
    fn at_start_an_output_that_never_had_your_volume_gets_it() {
        let mut pc = Pc::default();
        pc.plays_on("speakers", false);
        pc.slider(Some("speakers"), 0.3);
        assert_eq!(pc.plays_on("headphones", true), 0.3, "Spotify was open before AudioFocus");
        assert_eq!(pc.yours(), Some(0.3));
        // The mixer, while AudioFocus was closed
        pc.windows.insert("speakers", 0.8);
        assert_eq!(pc.plays_on("speakers", true), 0.8);
        assert_eq!(pc.yours(), Some(0.8));
        assert_eq!(pc.plays_on("headphones", true), 0.8, "they still had the 30% of before");
    }

    #[test]
    fn a_volume_you_chose_for_a_closed_app_counts_after_a_restart_too() {
        let mut pc = Pc::default();
        pc.plays_on("speakers", false);
        pc.slider(Some("speakers"), 0.3);
        pc.slider(None, 1.0);
        assert_eq!(pc.plays_on("speakers", true), 1.0);
        pc.slider(None, 0.5);
        assert_eq!(pc.plays_on("speakers", true), 0.5);
    }
}
