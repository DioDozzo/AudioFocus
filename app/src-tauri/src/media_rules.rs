// What the media players of Windows mean, apart from asking them (media_windows.rs), so that it's tested on
// the Mac too.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Playing,
    /// Paused, stopped or closed
    Silent,
    /// Between two songs, or while a file opens: it says nothing yet
    Changing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    /// Music, or an app that doesn't say what it plays
    Other,
}

/// One player, as Windows shows it now.
#[derive(Debug, Clone, Copy)]
pub struct Seen {
    pub app: &'static str,
    pub status: Status,
    pub kind: Kind,
}

/// The apps we follow: how Windows calls their player, and the name of their program, which is their ID
/// everywhere in AudioFocus. The browsers are players too, but the extension follows them, tab by tab.
const APPS: &[(&str, &str)] = &[
    // From the Store or not: their players have the name of the program (measured in guide 06)
    ("Spotify.exe", "spotify.exe"),
    ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "spotify.exe"),
    ("AppleMusic.exe", "applemusic.exe"),
    ("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", "applemusic.exe"),
    // Media Player and Movies & TV: Windows still calls them by their old names
    ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "microsoft.media.player.exe"),
    ("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo", "video.ui.exe"),
];

/// How Windows calls the apps of the Store that are this ID, e.g. Spotify from the Store for spotify.exe.
pub fn store_apps_of(id: &str) -> impl Iterator<Item = &'static str> + '_ {
    APPS.iter().filter(move |(name, of)| name.contains('!') && *of == id).map(|&(name, _)| name)
}

/// The ID of the app this player belongs to. None: not one of ours.
pub fn app_of(player: &str) -> Option<&'static str> {
    APPS.iter().find(|(name, _)| name.eq_ignore_ascii_case(player)).map(|&(_, id)| id)
}

/// The app a program of the Store belongs to, by the name Windows gives the program: the name of the app itself, and
/// its ID. The sound of Apple Music comes from another program of its package (measured in guide 06).
pub fn of_package(program: &str) -> Option<(&'static str, &'static str)> {
    let package = |name: &str| name.split_once('!').map(|(package, _)| package.to_lowercase());
    let wanted = package(program)?;
    APPS.iter().find(|(name, _)| package(name).as_ref() == Some(&wanted)).copied()
}

/// The players that aren't ours, by the name Windows gives them: each goes in the log once. If one of our apps
/// changes that name, an email with "Feedback" tells it.
#[derive(Default)]
pub struct Unknown(BTreeSet<String>);

impl Unknown {
    /// True the first time.
    pub fn is_new(&mut self, player: &str) -> bool {
        app_of(player).is_none() && self.0.insert(player.to_lowercase())
    }
}

/// The apps that play, and what.
pub type Now = BTreeMap<&'static str, Kind>;

/// What plays now. An app whose player went away was closed: it doesn't play.
pub fn playing(before: &Now, seen: &[Seen]) -> Now {
    let mut now = Now::new();
    for player in seen.iter().filter(|player| player.status == Status::Changing) {
        if let Some(&kind) = before.get(player.app) {
            now.insert(player.app, kind);
        }
    }
    // After those: an app may have more than one, and the one that plays counts
    for player in seen.iter().filter(|player| player.status == Status::Playing) {
        now.insert(player.app, player.kind);
    }
    now
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub app: &'static str,
    pub kind: Kind,
    pub started: bool,
}

/// The stops first. An app that goes from a film to a song stops the one and starts the other.
pub fn changes(before: &Now, now: &Now) -> Vec<Change> {
    let only_in = |these: &Now, others: &Now, started: bool| {
        let new = these.iter().filter(|(app, kind)| others.get(*app) != Some(kind));
        new.map(|(&app, &kind)| Change { app, kind, started }).collect::<Vec<_>>()
    };
    [only_in(before, now, false), only_in(now, before, true)].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOTIFY: &str = "spotify.exe";
    const PLAYS: Status = Status::Playing;

    fn seen(app: &'static str, status: Status, kind: Kind) -> Seen {
        Seen { app, status, kind }
    }

    #[test]
    fn only_our_apps_are_followed() {
        assert_eq!(app_of("Spotify.exe"), Some(SPOTIFY));
        assert_eq!(app_of("SPOTIFY.EXE"), Some(SPOTIFY));
        for name in ["AppleMusic.exe", "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"] {
            assert_eq!(app_of(name), Some("applemusic.exe"), "{name}");
        }
        for browser in ["MSEdge", "Chrome", "308046B0AF4A39CB", "firefox.exe", ""] {
            assert_eq!(app_of(browser), None, "{browser}");
        }
    }

    #[test]
    fn the_sound_of_another_program_of_the_app_is_the_app() {
        let app = "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App";
        for program in ["AppleInc.AppleMusicWin_nzyj5cx40ttqa!LibraryServer", app] {
            assert_eq!(of_package(program), Some((app, "applemusic.exe")));
        }
        assert_eq!(of_package("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"), None);
        assert_eq!(of_package("AppleMusic.exe"), None);
    }

    #[test]
    fn a_player_we_do_not_know_is_told_once() {
        let mut unknown = Unknown::default();
        assert!(!unknown.is_new("Spotify.exe"));
        assert!(unknown.is_new("AppleInc.AppleMusicWin_new!App") && !unknown.is_new("appleinc.applemusicwin_new!App"));
        assert!(unknown.is_new("vlc.exe"));
    }

    #[test]
    fn a_song_that_changes_is_no_pause() {
        let plays = playing(&Now::new(), &[seen(SPOTIFY, PLAYS, Kind::Other)]);
        let between = playing(&plays, &[seen(SPOTIFY, Status::Changing, Kind::Other)]);
        assert!(changes(&plays, &between).is_empty());
        // And an app that opens doesn't play yet
        assert!(playing(&Now::new(), &[seen(SPOTIFY, Status::Changing, Kind::Other)]).is_empty());
    }

    #[test]
    fn a_pause_and_a_closed_app_are_stops() {
        let plays = playing(&Now::new(), &[seen(SPOTIFY, PLAYS, Kind::Other)]);
        let stop = [Change { app: SPOTIFY, kind: Kind::Other, started: false }];
        assert_eq!(changes(&plays, &playing(&plays, &[seen(SPOTIFY, Status::Silent, Kind::Other)])), stop);
        assert_eq!(changes(&plays, &playing(&plays, &[])), stop);
    }

    #[test]
    fn of_two_players_of_an_app_the_one_that_plays_counts() {
        for order in [[Status::Silent, PLAYS], [PLAYS, Status::Silent]] {
            let both = order.map(|status| seen(SPOTIFY, status, Kind::Other));
            assert!(playing(&Now::new(), &both).contains_key(SPOTIFY));
        }
    }

    #[test]
    fn each_app_is_on_its_own() {
        let one = playing(&Now::new(), &[seen(SPOTIFY, PLAYS, Kind::Other)]);
        let other = playing(&one, &[seen(SPOTIFY, Status::Silent, Kind::Other), seen("applemusic.exe", PLAYS, Kind::Other)]);
        let changes = changes(&one, &other);
        assert_eq!(changes.iter().map(|c| (c.app, c.started)).collect::<Vec<_>>(), [(SPOTIFY, false), ("applemusic.exe", true)]);
    }

    #[test]
    fn from_a_film_to_a_song_the_film_stops() {
        let app = "microsoft.media.player.exe";
        let film = playing(&Now::new(), &[seen(app, PLAYS, Kind::Video)]);
        let song = playing(&film, &[seen(app, PLAYS, Kind::Other)]);
        let expected = [Change { app, kind: Kind::Video, started: false }, Change { app, kind: Kind::Other, started: true }];
        assert_eq!(changes(&film, &song), expected);
    }
}
