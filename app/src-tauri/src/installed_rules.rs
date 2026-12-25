// Which entries of the Start menu are apps you can choose, and which program each one opens. Without asking
// Windows (installed_windows.rs), so that it's tested on the Mac too.

/// An entry of the Start menu, as Windows describes it.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    /// How Windows calls the app. One of the Store has a "!": its package, then the app inside it
    pub app: String,
    /// What the shortcut opens. Empty for an app of the Store
    pub target: String,
    pub arguments: String,
}

/// What a package of the Store says about itself.
pub struct Package {
    pub folder: String,
    /// AppxManifest.xml
    pub manifest: String,
    /// MicrosoftGame.config: only the games have it
    pub game: Option<String>,
}

/// Why an entry isn't in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Out {
    /// It opens something else: a site, a guide, a game through its store
    NoProgram,
    OfWindows,
    Uninstaller,
    /// The extension follows the browsers. Also what is next to one: private browsing, a site opened as an app
    Browser,
    AudioFocus,
}

/// This computer, for `program_of`.
pub struct Computer<'a> {
    /// The folder of Windows
    pub windows: &'a str,
    /// The file name of AudioFocus
    pub audiofocus: &'a str,
    pub browsers: &'a [&'a str],
    pub package: &'a dyn Fn(&str) -> Option<Package>,
    pub exists: &'a dyn Fn(&str) -> bool,
}

/// The file name of the program an entry opens, in small letters: the ID of the app everywhere in AudioFocus.
pub fn program_of(entry: &Entry, computer: &Computer) -> Result<String, Out> {
    if let Some((_, id)) = crate::media_rules::of_package(&entry.app) {
        return Ok(id.to_string());
    }
    let of_store = || {
        let (family, app) = entry.app.split_once('!')?;
        let package = (computer.package)(family)?;
        // The manifest of a game only has the program that starts it
        let game = package.game.as_deref().and_then(|game| executable(game, "Executable", "Name", app).or_else(|| first(game, "Executable", "Name")));
        let program = game.or_else(|| executable(&package.manifest, "Application", "Executable", app))?;
        Some(format!(r"{}\{program}", package.folder))
    };
    let path = of_store().or_else(|| started_by_updater(entry)).unwrap_or_else(|| entry.target.clone()).to_lowercase();
    let (folder, id) = path.rsplit_once('\\').ok_or(Out::NoProgram)?;
    // An updater that doesn't say of which app isn't one
    if !id.ends_with(".exe") || id.contains(['/', ':']) || id == UPDATER {
        return Err(Out::NoProgram);
    }
    let of_windows = [&computer.windows.to_lowercase(), "%windir%", "%systemroot%"];
    if of_windows.iter().any(|windows| path.strip_prefix(windows).is_some_and(|rest| rest.starts_with('\\'))) {
        return Err(Out::OfWindows);
    }
    if id.contains("unins") {
        return Err(Out::Uninstaller);
    }
    if id == computer.audiofocus {
        return Err(Out::AudioFocus);
    }
    if computer.browsers.iter().any(|browser| *browser == id || (computer.exists)(&format!(r"{folder}\{browser}"))) {
        return Err(Out::Browser);
    }
    Ok(id.to_string())
}

const UPDATER: &str = "update.exe";

/// Many apps, like Discord, are opened by the program that updates them: "Update.exe --processStart Discord.exe".
/// It also gives them their name for Windows: "com.squirrel.Discord.Discord", with the program at the end.
fn started_by_updater(entry: &Entry) -> Option<String> {
    let (folder, updater) = entry.target.rsplit_once('\\')?;
    if !updater.eq_ignore_ascii_case(UPDATER) {
        return None;
    }
    let in_arguments = || {
        let program = entry.arguments.split_once("--processStart")?.1.trim_start_matches(['=', ' ']);
        match program.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().map(String::from),
            None => program.split_whitespace().next().map(String::from),
        }
    };
    let in_name = || Some(format!("{}.exe", entry.app.strip_prefix("com.squirrel.")?.split_once('.')?.1));
    in_arguments().or_else(in_name).map(|program| format!(r"{folder}\{program}"))
}

/// The opening tags with this name, e.g. <Application Id="App" Executable="WhatsApp.Root.exe">, without the name.
fn tags<'a>(xml: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let open = format!("<{name}");
    let starts: Vec<usize> = xml.match_indices(&open).map(|(at, _)| at + open.len()).collect();
    starts.into_iter().filter_map(|at| xml[at..].split('>').next()).filter(|tag| tag.starts_with(char::is_whitespace))
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let open = format!("{name}=");
    let at = tag.match_indices(&open).find(|(at, _)| tag[..*at].ends_with(char::is_whitespace))?.0;
    let value = &tag[at + open.len()..];
    let quote = value.chars().next().filter(|c| "\"'".contains(*c))?;
    let value = value[1..].split(quote).next()?;
    (!value.is_empty()).then(|| value.replace("&amp;", "&"))
}

/// The program of one app of a package, by its Id.
fn executable(xml: &str, tag: &str, program: &str, app: &str) -> Option<String> {
    tags(xml, tag).find(|tag| attribute(tag, "Id").as_deref() == Some(app)).and_then(|tag| attribute(tag, program))
}

fn first(xml: &str, tag: &str, program: &str) -> Option<String> {
    tags(xml, tag).find_map(|tag| attribute(tag, program))
}

/// An app of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    /// Where Windows finds its icon
    pub icon: String,
}

/// Each app once. A program may have more entries, like "Settings of X" next to X: X is the one that opens it as it is.
pub fn once_each(found: Vec<(Entry, Installed)>) -> Vec<Installed> {
    let mut apps: Vec<Installed> = Vec::new();
    let (plain, special): (Vec<_>, Vec<_>) =
        found.into_iter().partition(|(entry, _)| entry.arguments.trim().is_empty() || started_by_updater(entry).is_some());
    for (_, app) in plain.into_iter().chain(special) {
        if !apps.iter().any(|a| a.id == app.id) {
            apps.push(app);
        }
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHATSAPP: &str = r#"<Package><Properties><DisplayName>WhatsApp</DisplayName></Properties>
        <Applications><Application Id="Other" Executable="Other.exe"/>
        <Application
            Id="App" StartPage="x" Executable="WhatsApp.Root.exe" EntryPoint="Windows.FullTrustApplication"></Application></Applications></Package>"#;

    fn package(family: &str) -> Option<Package> {
        let (folder, manifest, game) = match family {
            "5319275A.WhatsAppDesktop_cv1g1gvanyjgm" => (r"C:\Program Files\WindowsApps\WhatsApp", WHATSAPP, None),
            "Microsoft.MinecraftUWP_8wekyb3d8bbwe" => (
                r"C:\Program Files\WindowsApps\Minecraft",
                r#"<Applications><Application Id="Game" Executable="GameLaunchHelper.exe">"#,
                Some(r#"<Game><ExecutableList><Executable Name="Minecraft.Windows.exe" Id="Game"/></ExecutableList></Game>"#.to_string()),
            ),
            "windows.immersivecontrolpanel_cw5n1h2txyewy" => {
                (r"C:\Windows\ImmersiveControlPanel", r#"<Application Id="microsoft.windows.immersivecontrolpanel" Executable="SystemSettings.exe">"#, None)
            }
            "www.youtube.com-54E21B02_pd8mbgmqs65xy" => (r"C:\Program Files\WindowsApps\YouTube", r#"<Application Id="App" uap10:HostId="PWA">"#, None),
            _ => return None,
        };
        Some(Package { folder: folder.into(), manifest: manifest.into(), game })
    }

    fn of(app: &str, target: &str, arguments: &str) -> Result<String, Out> {
        let entry = Entry { app: app.into(), target: target.into(), arguments: arguments.into() };
        let exists = |path: &str| path == r"c:\program files\google\chrome\application\chrome.exe";
        program_of(&entry, &Computer {
            windows: r"C:\Windows",
            audiofocus: "audiofocus.exe",
            browsers: &["firefox.exe", "chrome.exe"],
            package: &package,
            exists: &exists,
        })
    }

    fn id(id: &str) -> Result<String, Out> {
        Ok(id.to_string())
    }

    #[test]
    fn a_shortcut_is_the_program_it_opens() {
        assert_eq!(of("VideoLAN.VLC", r"C:\Program Files\VideoLAN\VLC\VLC.exe", ""), id("vlc.exe"));
        assert_eq!(of("Code", r"D:\Code\Code.exe", "--new-window"), id("code.exe"));
    }

    #[test]
    fn an_app_opened_by_its_updater_is_the_app() {
        let updater = r"C:\Users\x\AppData\Local\Discord\Update.exe";
        for arguments in ["--processStart Discord.exe", r#"--processStart "Discord.exe" --process-start-args "x""#, "--processStart=Discord.exe"] {
            assert_eq!(of("com.squirrel.Discord.Discord", updater, arguments), id("discord.exe"), "{arguments}");
        }
        assert_eq!(of("com.squirrel.Discord.Discord", updater, ""), id("discord.exe"), "without arguments");
        assert_eq!(of("x", r"C:\Other\Update.exe", ""), Err(Out::NoProgram));
    }

    #[test]
    fn an_app_of_the_store_is_the_program_in_its_package() {
        assert_eq!(of("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "", ""), id("whatsapp.root.exe"));
        assert_eq!(of("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "", ""), id("spotify.exe"));
        assert_eq!(of("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "", ""), id("microsoft.media.player.exe"));
        assert_eq!(of("Unknown_123!App", "", ""), Err(Out::NoProgram));
    }

    #[test]
    fn a_game_of_the_store_is_the_game_and_not_what_starts_it() {
        let game = of("Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game", "", "").unwrap();
        assert_eq!(game, "minecraft.windows.exe");
        assert!(crate::apps::GAMES.iter().any(|g| g.windows.contains(&game.as_str())));
    }

    #[test]
    fn what_is_not_an_app_stays_out() {
        for target in ["", "https://www.videolan.org/", "steam://rungameid/730", r"C:\Program Files\X\Guide.pdf", r"C:\Program Files\X\help.chm"] {
            assert_eq!(of("x", target, ""), Err(Out::NoProgram), "{target}");
        }
        for target in [r"C:\Windows\System32\cmd.exe", r"C:\WINDOWS\regedit.exe", r"%windir%\system32\control.exe"] {
            assert_eq!(of("x", target, ""), Err(Out::OfWindows), "{target}");
        }
        assert_eq!(of("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", "", ""), Err(Out::OfWindows));
        assert_eq!(of("x", r"C:\WindowsTools\x.exe", ""), id("x.exe"), "another folder");
        for target in [r"C:\X\unins000.exe", r"C:\X\Uninstall X.exe", r"C:\X\uninst.exe"] {
            assert_eq!(of("x", target, ""), Err(Out::Uninstaller), "{target}");
        }
        assert_eq!(of("x", r"C:\Users\x\AppData\Local\AudioFocus\AudioFocus.exe", ""), Err(Out::AudioFocus));
    }

    #[test]
    fn a_browser_and_what_is_next_to_it_stay_out() {
        assert_eq!(of("x", r"C:\Program Files\Mozilla Firefox\firefox.exe", ""), Err(Out::Browser));
        assert_eq!(of("Chrome._crx_x", r"C:\Program Files\Google\Chrome\Application\chrome_proxy.exe", "--app-id=x"), Err(Out::Browser));
        assert_eq!(of("www.youtube.com-54E21B02_pd8mbgmqs65xy!App", "", ""), Err(Out::NoProgram), "a site opened as an app");
    }

    #[test]
    fn an_app_with_more_entries_is_there_once() {
        let entry = |name: &str, arguments: &str| {
            let app = Installed { id: "obs64.exe".into(), name: name.into(), icon: String::new() };
            (Entry { arguments: arguments.into(), ..Default::default() }, app)
        };
        let apps = once_each(vec![entry("OBS Studio (safe mode)", "--safe-mode"), entry("OBS Studio", " "), entry("OBS", "")]);
        assert_eq!(apps.iter().map(|app| app.name.as_str()).collect::<Vec<_>>(), ["OBS Studio"]);
    }
}
