// What the media players of Windows mean, apart from asking them (media_windows.rs), so that it's tested on
// the Mac too.
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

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
pub const APPS: &[(&str, &str)] = &[
    // From the Store or not: their players have the name of the program (measured in guide 06)
    ("Spotify.exe", "spotify.exe"),
    ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "spotify.exe"),
    ("AppleMusic.exe", "applemusic.exe"),
    ("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", "applemusic.exe"),
    // From their site, then from the Store (measured in guide 42). Some versions have the name of the program
    ("Amazon Music.exe", "amazon music.exe"),
    ("Amazon.Music", "amazon music.exe"),
    ("AmazonMobileLLC.AmazonMusic_kc6t79cpj4tp0!AmazonMobileLLC.AmazonMusic", "amazon music.exe"),
    ("com.deezer.deezer-desktop", "deezer.exe"),
    ("Deezer.exe", "deezer.exe"),
    ("Deezer.62021768415AF_q7m17pa7q8kj0!Deezer.Music", "deezer.exe"),
    ("com.squirrel.TIDAL.TIDAL", "tidal.exe"),
    ("TIDAL.exe", "tidal.exe"),
    ("WiMPMusic.27241E05630EA_kn85bz84x7te4!TIDAL", "tidal.exe"),
    // Media Player and Movies & TV: Windows still calls them by their old names
    ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "microsoft.media.player.exe"),
    ("Microsoft.ZuneVideo_8wekyb3d8bbwe!Microsoft.ZuneVideo", "video.ui.exe"),
    ("PotPlayerMini64.exe", "potplayermini64.exe"),
];

/// The ID of the app this player belongs to. None: not one of ours.
pub fn app_of(player: &str) -> Option<&'static str> {
    APPS.iter().find(|(name, _)| name.eq_ignore_ascii_case(player)).map(|&(_, id)| id)
}

/// Video players that tell Windows "music" whatever they play (measured in guide 42).
const ALWAYS_VIDEO: &[&str] = &["potplayermini64.exe"];

/// What an app plays. `video`: its player says it's a video.
pub fn kind(app: &str, video: bool) -> Kind {
    if video || ALWAYS_VIDEO.contains(&app) { Kind::Video } else { Kind::Other }
}

/// The app a program of the Store belongs to, by the name Windows gives the program: the name of the app itself, and
/// its ID. The sound of Apple Music comes from another program of its package (measured in guide 06).
pub fn of_package(program: &str) -> Option<(&'static str, &'static str)> {
    let package = |name: &str| name.split_once('!').map(|(package, _)| package.to_lowercase());
    let wanted = package(program)?;
    APPS.iter().find(|(name, _)| package(name).as_ref() == Some(&wanted)).copied()
}

/// The players that aren't ours, by the name Windows gives them: each goes in the log once. If one of our apps
/// changes that name, the log that comes with a feedback tells it.
#[derive(Default)]
pub struct Unknown(BTreeSet<String>);

impl Unknown {
    /// True the first time.
    pub fn is_new(&mut self, player: &str) -> bool {
        app_of(player).is_none() && self.0.insert(player.to_lowercase())
    }
}

/// How long a player that just appeared has to prove that it plays.
const OPENS_WITHIN: Duration = Duration::from_secs(1);

/// Since when the player of each app is there. None: it was there before we looked, so it isn't opening.
pub struct Opened(BTreeMap<&'static str, Option<Instant>>);

impl Opened {
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// The players that are there now. `first`: we have just started to look.
    pub fn now(&mut self, apps: &[&'static str], first: bool, at: Instant) {
        self.0.retain(|app, _| apps.contains(app));
        for &app in apps {
            self.0.entry(app).or_insert((!first).then_some(at));
        }
    }

    pub fn is_opening(&self, app: &str, at: Instant) -> bool {
        self.0.get(app).copied().flatten().is_some_and(|since| at.saturating_duration_since(since) < OPENS_WITHIN)
    }

    pub fn any_opening(&self, at: Instant) -> bool {
        self.0.keys().any(|app| self.is_opening(app, at))
    }
}

/// While it opens, an app may say that it plays when it doesn't: TIDAL does, for 0.4 s (measured in guide 42). We
/// believe it once it sends sound.
pub fn believed(says: Status, opening: bool, sends_sound: bool) -> Status {
    if says == Status::Playing && opening && !sends_sound { Status::Changing } else { says }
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
    fn a_music_app_is_the_same_from_its_site_and_from_the_store() {
        for (player, app) in [
            ("Amazon Music.exe", "amazon music.exe"),
            ("Amazon.Music", "amazon music.exe"),
            ("AmazonMobileLLC.AmazonMusic_kc6t79cpj4tp0!AmazonMobileLLC.AmazonMusic", "amazon music.exe"),
            ("com.deezer.deezer-desktop", "deezer.exe"),
            ("Deezer.exe", "deezer.exe"),
            ("Deezer.62021768415AF_q7m17pa7q8kj0!deezer.music", "deezer.exe"),
            ("com.squirrel.TIDAL.TIDAL", "tidal.exe"),
            ("TIDAL.exe", "tidal.exe"),
            ("WiMPMusic.27241E05630EA_kn85bz84x7te4!TIDAL", "tidal.exe"),
        ] {
            assert_eq!(app_of(player), Some(app), "{player}");
        }
        // Nor the apps next to them that only show what plays
        for other in ["Amazify.AmazonMusic", "tidal-hifi", "com.deezer.other"] {
            assert_eq!(app_of(other), None, "{other}");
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
    fn a_video_player_that_always_says_music_plays_videos() {
        let pot = app_of("PotPlayerMini64.exe").unwrap();
        assert_eq!((kind(pot, false), kind(pot, true)), (Kind::Video, Kind::Video));
        // The others mean it: a song in Media Player isn't a film
        let media_player = "microsoft.media.player.exe";
        assert_eq!((kind(media_player, false), kind(media_player, true)), (Kind::Other, Kind::Video));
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
    fn an_app_that_opens_plays_only_when_you_hear_it() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut opened = Opened::new();
        opened.now(&[SPOTIFY], true, at(0));
        assert!(!opened.is_opening(SPOTIFY, at(0)), "it was open before AudioFocus");
        opened.now(&[SPOTIFY, "tidal.exe"], false, at(5_000));
        assert!(opened.is_opening("tidal.exe", at(5_400)) && !opened.is_opening(SPOTIFY, at(5_400)));
        // Another app opens or closes: nothing changes for this one
        opened.now(&["tidal.exe"], false, at(5_900));
        assert!(opened.any_opening(at(5_950)) && !opened.any_opening(at(6_000)));
        opened.now(&[], false, at(9_000));
        opened.now(&["tidal.exe"], false, at(10_000));
        assert!(opened.is_opening("tidal.exe", at(10_100)), "opened again");

        assert_eq!(believed(PLAYS, true, false), Status::Changing);
        assert_eq!(believed(PLAYS, true, true), PLAYS);
        assert_eq!(believed(PLAYS, false, false), PLAYS, "muted, or between two sounds");
        assert_eq!(believed(Status::Silent, true, true), Status::Silent);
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
