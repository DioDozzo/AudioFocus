// The apps AudioFocus controls: music to pause, and apps whose sound pauses the rest (music and
// browser videos).
use crate::settings::AddedApp;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// AudioFocus pauses and resumes it
    Music,
    /// Everything it plays pauses the rest: you added it while it played something that was neither a
    /// video nor a call (a podcast, a game)
    Sound,
    /// Its calls (it uses the microphone) and its videos (they keep the screen on) pause the rest, not
    /// its other sounds, like a new message
    Call,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppEntry {
    /// Bundle ID; its helper programs count too, e.g. "com.hnc.Discord.helper.Renderer". On Windows the
    /// name of its program in small letters, e.g. "discord.exe"
    pub id: String,
    pub name: String,
    pub role: Role,
    pub enabled: bool,
    /// Not in BUILT_IN: a built-in app you removed and added back isn't "added"
    pub added: bool,
    /// A film in it pauses for other sounds and plays again after, like the music
    pub film: bool,
    /// A film that only pauses for voice messages and calls: see `films::How::System`
    pub only_for_apps: bool,
}

impl AppEntry {
    pub fn new(id: String, name: String, role: Role, enabled: bool, added: bool) -> AppEntry {
        let film = crate::films::find(&id);
        AppEntry { id, name, role, enabled, added, film: film.is_some(), only_for_apps: film.is_some_and(|f| f.only_for_apps()) }
    }
}

#[cfg(target_os = "macos")]
const BUILT_IN: &[(&str, &str, Role)] = &[
    ("com.spotify.client", "Spotify", Role::Music),
    ("com.apple.Music", "Apple Music", Role::Music),
    ("net.whatsapp.WhatsApp", "WhatsApp", Role::Call),
    ("com.hnc.Discord", "Discord", Role::Call),
    ("com.tinyspeck.slackmacgap", "Slack", Role::Call),
    // Films: a video sends sound and keeps the screen on, like in a call app
    ("com.apple.QuickTimePlayerX", "QuickTime Player", Role::Call),
    ("com.apple.TV", "TV", Role::Call),
];
#[cfg(not(target_os = "macos"))]
use BUILT_IN_WINDOWS as BUILT_IN;

/// Tested on the Mac too.
#[cfg(any(not(target_os = "macos"), test))]
const BUILT_IN_WINDOWS: &[(&str, &str, Role)] = &[
    ("spotify.exe", "Spotify", Role::Music),
    ("applemusic.exe", "Apple Music", Role::Music),
    ("amazon music.exe", "Amazon Music", Role::Music),
    ("deezer.exe", "Deezer", Role::Music),
    ("tidal.exe", "TIDAL", Role::Music),
    ("whatsapp.root.exe", "WhatsApp", Role::Call),
    ("discord.exe", "Discord", Role::Call),
    ("slack.exe", "Slack", Role::Call),
    ("zoom.exe", "Zoom", Role::Call),
    ("ms-teams.exe", "Microsoft Teams", Role::Call),
    ("telegram.exe", "Telegram", Role::Call), // from the Store too
    ("viber.exe", "Viber", Role::Call),
    ("signal.exe", "Signal", Role::Call),
    // The meetings only. The Webex app may listen for the devices near you with the microphone also without a
    // call: it would pause the music for as long as it's open
    ("atmgr.exe", "Webex Meetings", Role::Call),
    ("microsoft.media.player.exe", "Media Player", Role::Call),
    ("wmplayer.exe", "Windows Media Player", Role::Call), // the old one, still in Windows 11
    ("video.ui.exe", "Movies & TV", Role::Call),
    ("potplayermini64.exe", "PotPlayer", Role::Call),
];

/// A game: added to the list, all its sounds count, whatever it plays at that moment (a film, a voice
/// chat with the microphone). Games are never in the list by themselves: one you haven't added
/// touches nothing.
pub struct Game {
    pub name: &'static str,
    /// Bundle IDs; each one counts with its helper programs, e.g. "com.riotgames.LeagueofLegends"
    /// is the launcher and the game. The first is the app you see in the list.
    pub mac: &'static [&'static str],
    /// The names of its programs, in small letters: the game, its own launcher and their helpers. The
    /// launcher of War Thunder isn't here: it's just "launcher.exe"
    pub windows: &'static [&'static str],
}

impl Game {
    fn programs(&self) -> &'static [&'static str] {
        if cfg!(target_os = "macos") { self.mac } else { self.windows }
    }

    fn has(&self, id: &str) -> bool {
        self.programs().iter().any(|program| helper_of(program, id))
    }
}

/// The 15 most played games (18 Dec 2026) and The Sims 4. To add a game: one line. An empty `mac`:
/// no Mac version, or its name isn't known yet.
pub const GAMES: &[Game] = &[
    Game { name: "Counter-Strike 2", mac: &[], windows: &["cs2.exe"] },
    Game { name: "Fortnite", mac: &[], windows: &["fortniteclient-win64-shipping.exe", "fortnitelauncher.exe"] },
    // On the Mac the launcher (LeagueClient) and the game (GameClient) share the name
    Game { name: "League of Legends", mac: &["com.riotgames.LeagueofLegends"], windows: &["league of legends.exe", "leagueclient.exe", "leagueclientux.exe", "leagueclientuxrender.exe"] },
    Game { name: "Valorant", mac: &[], windows: &["valorant-win64-shipping.exe", "valorant.exe"] },
    // The Java edition runs as "java", like any program written in Java: only its launcher is here
    Game { name: "Minecraft", mac: &["com.mojang.minecraftlauncher"], windows: &["minecraft.windows.exe", "minecraftlauncher.exe", "minecraft.exe"] },
    Game { name: "Roblox", mac: &["com.roblox.RobloxPlayer"], windows: &["robloxplayerbeta.exe"] },
    Game { name: "Dota 2", mac: &["com.valvesoftware.dota2"], windows: &["dota2.exe"] },
    Game { name: "PUBG", mac: &[], windows: &["tslgame.exe"] },
    // On Windows the first Path of Exile has the same names
    Game { name: "Path of Exile 2", mac: &[], windows: &["pathofexile.exe", "pathofexilesteam.exe"] },
    Game { name: "Deadlock", mac: &[], windows: &["deadlock.exe", "project8.exe"] },
    Game { name: "Apex Legends", mac: &[], windows: &["r5apex.exe", "r5apex_dx12.exe"] },
    Game { name: "Slay the Spire 2", mac: &["com.megacrit.SlayTheSpire2"], windows: &["slaythespire2.exe"] },
    // The launcher, and the game inside it
    Game { name: "War Thunder", mac: &["com.gaijinent.WarThunderDL", "com.gaijinent.WarThunder"], windows: &["aces.exe"] },
    Game { name: "Rainbow Six Siege", mac: &[], windows: &["rainbowsix.exe", "rainbowsix_dx11.exe", "rainbowsix_vulkan.exe"] },
    Game { name: "Call of Duty", mac: &[], windows: &["cod.exe", "sp26-cod.exe"] },
    Game { name: "The Sims 4", mac: &["com.ea.mac.thesims4"], windows: &["ts4_x64.exe", "ts4_dx9_x64.exe", "ts4.exe", "ts4_launcher_x64.exe"] },
    // Starts League of Legends, Valorant and the other Riot games only. Stores like Steam aren't here:
    // you may watch a trailer in them.
    Game { name: "Riot Client", mac: &["com.riotgames.RiotGames.RiotClient"], windows: &["riotclientservices.exe", "riot client.exe", "riotclientux.exe", "riotclientuxrender.exe"] },
];

/// The game the program `id` belongs to, if it's a game.
pub fn game(id: &str) -> Option<&'static Game> {
    GAMES.iter().find(|game| game.has(id))
}

pub fn is_game(id: &str) -> bool {
    game(id).is_some()
}

/// The role of an app you add now, from what it plays: a video or a call, or another sound. A game
/// is always a game: it may show a film or keep the screen on, and its voice chat uses the microphone.
pub fn role_when_added(id: &str, video_or_call: bool) -> Role {
    if video_or_call && !is_game(id) { Role::Call } else { Role::Sound }
}

#[cfg(target_os = "macos")]
pub const AUDIOFOCUS: &str = "com.audiofocus.desktop";

/// Browsers are followed by the extension, tab by tab: Core Audio sees each one as a single app.
#[cfg(target_os = "macos")]
const NOT_ADDABLE: &[&str] = &[
    AUDIOFOCUS,
    "org.mozilla.firefox",
    "com.google.Chrome",
    "company.thebrowser.Browser",
    "com.apple.Safari",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "com.operasoftware.Opera",
];
#[cfg(not(target_os = "macos"))]
pub use NOT_ADDABLE_WINDOWS as NOT_ADDABLE;

/// AudioFocus itself isn't here: `programs` never names it.
#[cfg(any(not(target_os = "macos"), test))]
pub const NOT_ADDABLE_WINDOWS: &[&str] = &["firefox.exe", "chrome.exe", "msedge.exe", "arc.exe", "brave.exe", "vivaldi.exe", "opera.exe"];

pub fn all(disabled: &[String], added: &[AddedApp], removed: &[String]) -> Vec<AppEntry> {
    let built_in = BUILT_IN
        .iter()
        .filter(|(id, _, _)| !removed.iter().any(|r| r == id))
        .map(|&(id, name, role)| (id.to_string(), name.to_string(), role, false));
    // An app you added that is built in now, like QuickTime: only once, as built in
    let added = added
        .iter()
        .filter(|a| !BUILT_IN.iter().any(|(id, _, _)| *id == a.id))
        // A game you added during a film, before AudioFocus knew it
        .map(|a| (a.id.clone(), a.name.clone(), if is_game(&a.id) { Role::Sound } else { a.role }, true));
    built_in
        .chain(added)
        .map(|(id, name, role, added)| {
            let enabled = !disabled.contains(&id);
            AppEntry::new(id, name, role, enabled, added)
        })
        .collect()
}

pub fn built_in(id: &str) -> Option<(&'static str, Role)> {
    BUILT_IN.iter().find(|(b, _, _)| *b == id).map(|&(_, name, role)| (name, role))
}

pub fn removed_built_ins(apps: &[AppEntry]) -> Vec<String> {
    BUILT_IN
        .iter()
        .filter(|(id, _, _)| !apps.iter().any(|a| a.id == *id))
        .map(|(id, _, _)| id.to_string())
        .collect()
}

/// True if the program `process` is the app itself or one of its helpers.
pub fn same_app(app: &str, process: &str) -> bool {
    helper_of(app, process) || (cfg!(windows) && same_game(app, process, |game| game.windows))
}

/// On Windows the launcher of a game and the game have nothing in common in their names.
fn same_game(app: &str, process: &str, programs: impl Fn(&Game) -> &'static [&'static str]) -> bool {
    GAMES.iter().any(|game| [app, process].iter().all(|id| programs(game).contains(id)))
}

/// On Windows, programs that play for the app that opened them: the web pages inside an app, the meetings of Zoom,
/// and the songs of TIDAL.
#[cfg(any(windows, test))]
pub fn plays_for_its_opener(program: &str) -> bool {
    ["msedgewebview2.exe", "cpthost.exe", "tidalplayer.exe"].contains(&program)
}

/// The app that web pages inside an app are made for, from the command line of msedgewebview2.exe. In small letters.
#[cfg(any(windows, test))]
pub fn made_for(command_line: &str) -> Option<String> {
    let (before, name) = command_line.split_once("--webview-exe-name=")?;
    // A name with spaces has quotes, around it or around the whole argument
    let name = match name.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None if before.ends_with('"') => name.split('"').next()?,
        None => name.split(char::is_whitespace).next()?,
    };
    (!name.is_empty()).then(|| name.to_lowercase())
}

/// The name that stands for all the programs of a game, so that the list has it once.
#[cfg(any(windows, test))]
fn one_name<'a>(program: &'a str, programs: impl Fn(&Game) -> &'static [&'static str]) -> &'a str {
    GAMES.iter().map(programs).find(|names| names.contains(&program)).map_or(program, |names| names[0])
}

/// Two apps found playing: on Windows a game and its launcher are one.
fn one_app(a: &str, b: &str) -> bool {
    a == b || (cfg!(windows) && same_app(a, b))
}

fn helper_of(app: &str, process: &str) -> bool {
    process
        .strip_prefix(app)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// An app found on this computer, e.g. one you can add.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    /// What it would be if you added it now
    pub role: Role,
    /// It's here only because it's on this computer: we haven't heard it. Never on the Mac
    pub installed: bool,
}

pub fn candidates(known: &[AppEntry]) -> Vec<Candidate> {
    // The built-in apps you removed are always there to add back, playing or not
    let removed = removed_built_ins(known).into_iter().filter_map(|id| {
        let (name, role) = built_in(&id)?;
        Some(Candidate { id, name: name.to_string(), role, installed: false })
    });
    let mut found: Vec<Candidate> = Vec::new();
    for (program, video_or_call) in crate::sound_sources::programs_using_audio() {
        let Some(app) = find_app(&program) else { continue };
        let role = role_when_added(&app.id, video_or_call);
        // An app can play with several programs: one video or call is enough
        if let Some(f) = found.iter_mut().find(|f| one_app(&f.id, &app.id) && video_or_call) {
            f.role = role;
        }
        if !is_taken(&app.id, known, &found) {
            found.push(Candidate { role, ..app });
        }
    }
    found.sort_by_key(|c| c.name.to_lowercase());
    with_installed(removed.chain(found).collect(), installed(), known)
}

/// In your list, in the ones to add, or not to add at all.
fn is_taken(id: &str, known: &[AppEntry], found: &[Candidate]) -> bool {
    known.iter().any(|k| same_app(&k.id, id))
        || NOT_ADDABLE.iter().any(|browser| same_app(browser, id))
        || found.iter().any(|f| one_app(&f.id, id))
}

/// After the apps we heard, the others of this computer: (ID, name in the Start menu).
fn with_installed(mut list: Vec<Candidate>, installed: Vec<(String, String)>, known: &[AppEntry]) -> Vec<Candidate> {
    let heard = list.len();
    for (id, name) in installed {
        if !is_taken(&id, known, &list) {
            // It plays nothing now to tell from: like an app with videos and calls, so that its notifications don't count
            let role = built_in(&id).map_or_else(|| role_when_added(&id, true), |(_, role)| role);
            list.push(Candidate { name: our_name(&id).map_or(name, String::from), id, role, installed: true });
        }
    }
    list[heard..].sort_by_key(|c| c.name.to_lowercase());
    list
}

/// How we call an app we know, whatever its program says.
fn our_name(id: &str) -> Option<&'static str> {
    game(id).map(|game| game.name).or(built_in(id).map(|(name, _)| name))
}

/// The apps of this computer, as we read them last.
fn installed() -> Vec<(String, String)> {
    #[cfg(windows)]
    return crate::installed::known().into_iter().map(|app| (one_name(&app.id, |game| game.windows).to_string(), app.name)).collect();
    #[cfg(not(windows))]
    Vec::new()
}

/// The app a program belongs to, e.g. "Discord Helper (Renderer)" → Discord. Remembered: Spotlight
/// and plutil take a moment, and the window asks every 2 s. One not found is looked up again after a
/// while: Spotlight may not know yet an app you just installed.
#[cfg(target_os = "macos")]
pub fn find_app(bundle_id: &str) -> Option<Candidate> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    const LOOK_AGAIN_AFTER: Duration = Duration::from_secs(60);
    static FOUND: Mutex<Option<HashMap<String, (Instant, Option<Candidate>)>>> = Mutex::new(None);
    if let Some((at, found)) = FOUND.lock().unwrap().get_or_insert_with(HashMap::new).get(bundle_id)
        && (found.is_some() || at.elapsed() < LOOK_AGAIN_AFTER)
    {
        return found.clone();
    }
    let found = look_up_app(bundle_id);
    let entry = (Instant::now(), found.clone());
    FOUND.lock().unwrap().get_or_insert_with(HashMap::new).insert(bundle_id.to_string(), entry);
    found
}

#[cfg(target_os = "macos")]
fn look_up_app(bundle_id: &str) -> Option<Candidate> {
    use std::process::Command;
    let safe = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    if !bundle_id.chars().all(safe) {
        return None;
    }
    let found = Command::new("mdfind")
        .arg(format!("kMDItemCFBundleIdentifier == \"{bundle_id}\""))
        .output()
        .ok()?;
    let path = String::from_utf8_lossy(&found.stdout).lines().next()?.to_string();
    // The outermost .app: helpers live inside their app
    let end = path.find(".app")? + ".app".len();
    let app = &path[..end];
    // The Mac's own programs, like the sound of the charger: not apps you open. Apple Music, FaceTime
    // and the others you open are in /System/Applications.
    if app.starts_with("/System/Library/") {
        return None;
    }
    let plist = format!("{app}/Contents/Info.plist");
    let read = |key: &str| {
        Command::new("plutil")
            .args(["-extract", key, "raw", "-o", "-", &plist])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let id = read("CFBundleIdentifier")?;
    let file_name = || app.rsplit('/').next().map(|f| f.trim_end_matches(".app").to_string());
    let name = read("CFBundleDisplayName").or_else(|| read("CFBundleName")).or_else(file_name)?;
    Some(Candidate { role: built_in(&id).map_or(Role::Sound, |(_, role)| role), id, name, installed: false })
}

#[cfg(target_os = "macos")]
pub fn symbol(id: &str) -> Option<String> {
    use std::ffi::{c_char, c_void, CStr, CString};
    unsafe extern "C" {
        fn af_app_glyph(bundle_id: *const c_char) -> *mut c_char;
        fn af_system_symbol(name: *const c_char) -> *mut c_char;
        fn free(pointer: *mut c_void);
    }
    let system = id.strip_prefix("sf:");
    let name = CString::new(system.unwrap_or(id)).ok()?;
    unsafe {
        let png = if system.is_some() { af_system_symbol(name.as_ptr()) } else { af_app_glyph(name.as_ptr()) };
        if png.is_null() {
            return None;
        }
        let text = CStr::from_ptr(png).to_string_lossy().into_owned();
        free(png.cast());
        Some(text)
    }
}

#[cfg(windows)]
pub fn symbol(id: &str) -> Option<String> {
    // Of a game you may have opened only the launcher
    let of_game = game(id).map_or(&[][..], |game| game.windows);
    std::iter::once(id).chain(of_game.iter().copied()).find_map(crate::programs::symbol)
}

/// The app of a program that has played since AudioFocus opened. None for the programs of Windows
/// itself: not apps you open.
#[cfg(windows)]
pub fn find_app(program: &str) -> Option<Candidate> {
    let app = crate::programs::seen(program).filter(|app| !app.of_windows)?;
    let id = one_name(&app.id, |game| game.windows).to_string();
    Some(Candidate { role: Role::Sound, name: our_name(&app.id).map_or(app.name, String::from), id, installed: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn helpers_count_but_similar_names_do_not() {
        assert!(same_app("com.hnc.Discord", "com.hnc.Discord.helper.Renderer"));
        assert!(same_app("com.tinyspeck.slackmacgap", "com.tinyspeck.slackmacgap"));
        assert!(!same_app("com.hnc.Discord", "com.hnc.DiscordOther"));
        assert!(!same_app("com.hnc.Discord", "net.whatsapp.WhatsApp"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn your_choices_are_kept() {
        let added = [AddedApp { id: "us.zoom.xos".into(), name: "Zoom".into(), role: Role::Call }];
        let apps = all(&["net.whatsapp.WhatsApp".into()], &added, &["com.tinyspeck.slackmacgap".into()]);
        assert!(!apps.iter().any(|a| a.name == "Slack"), "removed");
        assert_eq!(removed_built_ins(&apps), ["com.tinyspeck.slackmacgap"]);
        let whatsapp = apps.iter().find(|a| a.name == "WhatsApp").unwrap();
        assert!(!whatsapp.enabled && !whatsapp.added);
        let zoom = apps.last().unwrap();
        assert!(zoom.enabled && zoom.added && zoom.role == Role::Call);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_you_added_that_is_built_in_now_is_there_once() {
        let added = [AddedApp { id: "com.apple.QuickTimePlayerX".into(), name: "QuickTime Player".into(), role: Role::Call }];
        let apps = all(&[], &added, &[]);
        let quicktime: Vec<_> = apps.iter().filter(|a| a.id == "com.apple.QuickTimePlayerX").collect();
        assert_eq!(quicktime.len(), 1);
        assert!(!quicktime[0].added && quicktime[0].film && quicktime[0].enabled);
        assert!(apps.iter().any(|a| a.id == "com.apple.TV" && a.film));
        assert!(!apps.iter().any(|a| a.id == "com.hnc.Discord" && a.film));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_game_is_a_game_whatever_it_plays_when_you_add_it() {
        let sims = "com.ea.mac.thesims4";
        // Screen on (a film, a menu) or microphone (voice chat): still a game
        assert_eq!(role_when_added(sims, true), Role::Sound);
        assert_eq!(role_when_added(sims, false), Role::Sound);
        // Its helpers too: the League of Legends game and its launcher
        assert_eq!(role_when_added("com.riotgames.LeagueofLegends.GameClient", true), Role::Sound);
        assert_eq!(role_when_added("com.riotgames.LeagueofLegends.LeagueClient", true), Role::Sound);
        // Any other app: as before
        assert_eq!(role_when_added("us.zoom.xos", true), Role::Call);
        assert_eq!(role_when_added("us.zoom.xos", false), Role::Sound);
        // Stores aren't games
        assert!(!is_game("com.valvesoftware.steam"));
        assert!(!is_game("com.ea.mac.eaapp"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn games_are_in_the_list_only_once_you_add_them() {
        let apps = all(&[], &[], &[]);
        assert!(!apps.iter().any(|a| is_game(&a.id)));
        // Added during a film, before AudioFocus knew it: a game now
        let added = [AddedApp { id: "com.roblox.RobloxPlayer".into(), name: "Roblox".into(), role: Role::Call }];
        let roblox = all(&[], &added, &[]).pop().unwrap();
        assert!(roblox.role == Role::Sound && roblox.added);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_apps_of_the_computer_come_after_the_ones_we_heard() {
        let known = all(&[], &[], &["com.hnc.Discord".into()]);
        let heard = Candidate { id: "us.zoom.xos".into(), name: "Zoom".into(), role: Role::Sound, installed: false };
        let on_this_computer = ["us.zoom.xos", "org.videolan.vlc", "com.spotify.client", "com.google.Chrome", "com.roblox.RobloxPlayer", "com.hnc.Discord", "app.beta"];
        let named = on_this_computer.map(|id| (id.to_string(), format!("{} (Start menu)", id.rsplit('.').next().unwrap()))).to_vec();
        let list = with_installed(vec![heard], named, &known);
        let list: Vec<_> = list.iter().map(|c| (c.name.as_str(), c.role, c.installed)).collect();
        // Not Spotify, already in your list, nor a browser. The ones we know with our name
        assert_eq!(list, [
            ("Zoom", Role::Sound, false),
            ("beta (Start menu)", Role::Call, true),
            ("Discord", Role::Call, true),
            ("Roblox", Role::Sound, true),
            ("vlc (Start menu)", Role::Call, true),
        ]);
    }

    #[test]
    fn every_game_is_listed_once() {
        assert_eq!(GAMES.len(), 17);
        for game in GAMES {
            assert_eq!(GAMES.iter().filter(|g| g.name == game.name).count(), 1, "{}", game.name);
        }
    }

    #[test]
    fn the_names_of_the_windows_games_can_be_found() {
        for game in GAMES {
            assert!(!game.windows.is_empty(), "{} has no Windows name", game.name);
            for name in game.windows {
                assert!(name.ends_with(".exe") && *name == name.to_lowercase(), "{name}");
                assert_eq!(GAMES.iter().filter(|g| g.windows.contains(name)).count(), 1, "{name}");
            }
        }
        let generic = ["launcher.exe", "steam.exe", "epicgameslauncher.exe", "eadesktop.exe", "javaw.exe"];
        assert!(!GAMES.iter().any(|g| generic.iter().any(|name| g.windows.contains(name))));
    }

    #[test]
    fn on_windows_the_programs_of_a_game_are_one_app() {
        let one = |a: &str, b: &str| same_game(a, b, |game| game.windows);
        assert!(one("leagueclientux.exe", "league of legends.exe"), "the launcher and the game");
        assert!(!one("league of legends.exe", "valorant-win64-shipping.exe"));
        assert!(!one("discord.exe", "discord.exe"), "not a game");
        assert_eq!(one_name("leagueclientux.exe", |game| game.windows), "league of legends.exe");
        assert_eq!(one_name("discord.exe", |game| game.windows), "discord.exe");
    }

    #[test]
    fn the_call_apps_of_windows_are_in_the_list() {
        for (id, name) in [
            ("whatsapp.root.exe", "WhatsApp"),
            ("discord.exe", "Discord"),
            ("slack.exe", "Slack"),
            ("zoom.exe", "Zoom"),
            ("ms-teams.exe", "Microsoft Teams"),
            ("telegram.exe", "Telegram"),
            ("viber.exe", "Viber"),
            ("signal.exe", "Signal"),
            ("atmgr.exe", "Webex Meetings"),
        ] {
            assert!(BUILT_IN_WINDOWS.contains(&(id, name, Role::Call)), "{name}");
        }
        // It may keep the microphone on without a call, to find the devices near you: the music would never come back
        assert!(!BUILT_IN_WINDOWS.iter().any(|(id, _, _)| *id == "ciscocollabhost.exe"));
    }

    #[test]
    fn the_music_apps_of_windows_are_in_the_list_and_have_a_player() {
        for (id, name) in [
            ("spotify.exe", "Spotify"),
            ("applemusic.exe", "Apple Music"),
            ("amazon music.exe", "Amazon Music"),
            ("deezer.exe", "Deezer"),
            ("tidal.exe", "TIDAL"),
        ] {
            assert!(BUILT_IN_WINDOWS.contains(&(id, name, Role::Music)), "{name}");
        }
        for (id, name, _) in BUILT_IN_WINDOWS.iter().filter(|(_, _, role)| *role == Role::Music) {
            assert!(crate::media_rules::APPS.iter().any(|(_, app)| app == id), "AudioFocus doesn't know how Windows calls the player of {name}");
            #[cfg(windows)]
            assert!(crate::music::PLAYERS.iter().any(|player| player.bundle_id() == *id), "nothing pauses {name}");
        }
    }

    #[test]
    fn the_video_apps_of_windows_are_in_the_list() {
        for (id, name) in [
            ("microsoft.media.player.exe", "Media Player"),
            ("video.ui.exe", "Movies & TV"),
            ("potplayermini64.exe", "PotPlayer"),
        ] {
            assert!(BUILT_IN_WINDOWS.contains(&(id, name, Role::Call)), "{name}");
            assert!(crate::media_rules::APPS.iter().any(|(_, app)| *app == id), "{name}");
            #[cfg(windows)]
            assert!(crate::films::find(id).is_some(), "nothing pauses {name}");
        }
        for silent in ["vlc.exe", "mpc-hc64.exe", "mpc-hc.exe"] {
            assert!(!BUILT_IN_WINDOWS.iter().any(|(id, _, _)| *id == silent), "{silent} can't be paused");
        }
        #[cfg(windows)]
        for film in crate::films::FILMS {
            assert!(built_in(film.id).is_some_and(|(name, _)| name == film.name), "{}", film.name);
        }
    }

    #[test]
    fn the_names_of_the_windows_apps_can_be_found_and_are_only_theirs() {
        for (id, name, _) in BUILT_IN_WINDOWS {
            assert!(id.ends_with(".exe") && *id == id.to_lowercase(), "{id}");
            assert_eq!(BUILT_IN_WINDOWS.iter().filter(|(i, n, _)| i == id || n == name).count(), 1, "{id}");
            assert!(!GAMES.iter().any(|game| game.windows.contains(id)), "{id} is a game");
            assert!(!NOT_ADDABLE_WINDOWS.contains(id), "{id} is a browser");
            assert!(!plays_for_its_opener(id), "{id} would count as the program that opened it");
        }
    }

    #[test]
    fn the_sound_of_a_helper_belongs_to_the_app_that_opened_it() {
        for helper in ["msedgewebview2.exe", "cpthost.exe", "tidalplayer.exe"] {
            assert!(plays_for_its_opener(helper), "{helper}");
        }
        assert!(!plays_for_its_opener("ms-teams.exe") && !plays_for_its_opener("explorer.exe"));
    }

    #[test]
    fn the_web_pages_inside_an_app_say_which_app_it_is() {
        let of = |arguments: &str| made_for(&format!(r#""C:\Program Files (x86)\Microsoft\EdgeWebView\msedgewebview2.exe" {arguments}"#));
        assert_eq!(of("--type=renderer --webview-exe-name=ms-teams.exe --lang=en-US").as_deref(), Some("ms-teams.exe"));
        assert_eq!(of("--webview-exe-name=WhatsApp.Root.exe").as_deref(), Some("whatsapp.root.exe"));
        assert_eq!(of(r#"--webview-exe-name="My App.exe" --lang=en-US"#).as_deref(), Some("my app.exe"));
        assert_eq!(of(r#""--webview-exe-name=My App.exe" --lang=en-US"#).as_deref(), Some("my app.exe"));
        for nothing in ["--type=crashpad-handler", "--webview-exe-name=", "--webview-exe-name= --lang=en-US"] {
            assert_eq!(of(nothing), None, "{nothing}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn an_app_you_added_that_is_built_in_now_is_there_once() {
        for (id, name, role) in [("zoom.exe", "Zoom", Role::Call), ("deezer.exe", "Deezer", Role::Music)] {
            let added = [AddedApp { id: id.into(), name: "As you added it".into(), role: Role::Sound }];
            let apps = all(&[id.into()], &added, &[]);
            let found: Vec<_> = apps.iter().filter(|a| a.id == id).collect();
            assert!(found.len() == 1 && found[0].name == name && found[0].role == role, "{id}");
            assert!(!found[0].added && !found[0].enabled, "switched off, as you left it");
        }
    }

    /// Reads the apps using the audio now: run with `cargo test -- --ignored --nocapture`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn lists_apps_using_audio_now() {
        let known = all(&[], &[], &[]);
        for c in candidates(&known) {
            println!("{c:?}");
        }
    }
}
