// The apps of this computer, from the list of the Start menu: programs and apps of the Store, with their names and
// their icons. Which entries count is in installed_rules.rs.
use crate::installed_rules::{Computer, Entry, Installed, Out, Package, once_each, program_of};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_Link_Arguments, PKEY_Link_TargetParsingPath};
use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, KF_FLAG_DEFAULT, SHGetKnownFolderItem,
    SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR};

/// What we read last. None: not yet.
static APPS: Mutex<Option<Vec<Installed>>> = Mutex::new(None);
/// Held while we read: one at a time.
static READING: Mutex<()> = Mutex::new(());

/// The apps we read last: it never waits.
pub fn known() -> Vec<Installed> {
    APPS.lock().unwrap().clone().unwrap_or_default()
}

/// Where the icon of an app is. The first time it waits for the list.
pub fn icon_of(id: &str) -> Option<String> {
    read_once();
    APPS.lock().unwrap().as_ref()?.iter().find(|app| app.id == id).map(|app| app.icon.clone())
}

fn read_once() {
    let _one = READING.lock().unwrap();
    if APPS.lock().unwrap().is_none() {
        read();
    }
}

/// When AudioFocus opens, away from everything else.
pub fn start() {
    std::thread::spawn(read_once);
}

/// Reads the list again, e.g. because you installed an app. Not twice together.
pub fn read_again() {
    std::thread::spawn(|| {
        if let Ok(_one) = READING.try_lock() {
            read();
        }
    });
}

fn read() {
    let since = Instant::now();
    match crate::programs::with_shell(entries) {
        Some(Ok((apps, out))) => {
            log!("{} apps in the Start menu, in {} ms. Left out: {out:?}", apps.len(), since.elapsed().as_millis());
            *APPS.lock().unwrap() = Some(apps);
        }
        // What we knew stays. The first time an empty list: asking for every icon would only fail again
        failed => {
            log!("the apps of the Start menu: {}", failed.and_then(Result::err).map_or("no answer".into(), |e| e.to_string()));
            APPS.lock().unwrap().get_or_insert_default();
        }
    }
}

/// The apps, and how many entries we left out for each reason.
fn entries() -> windows::core::Result<(Vec<Installed>, BTreeMap<Out, usize>)> {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let me = std::env::current_exe().ok().and_then(|me| Some(me.file_name()?.to_string_lossy().to_lowercase())).unwrap_or_default();
    let computer = Computer {
        windows: &windows,
        audiofocus: &me,
        browsers: crate::apps::NOT_ADDABLE,
        package: &package,
        exists: &|path| Path::new(path).exists(),
    };
    let (mut apps, mut out) = (Vec::new(), BTreeMap::new());
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, HANDLE::default())?;
        let list: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut next = [None];
            let mut read = 0;
            if list.Next(&mut next, Some(&mut read)).is_err() || read == 0 {
                break;
            }
            let Some(item) = next[0].take() else { break };
            let text = |found: windows::core::Result<PWSTR>| found.ok().and_then(owned);
            let (Some(name), Some(place)) = (text(item.GetDisplayName(SIGDN_NORMALDISPLAY)), text(item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING))) else {
                continue;
            };
            // Without the folder in front Windows doesn't find most of them again
            let icon = format!(r"shell:AppsFolder\{place}");
            let Ok(item) = item.cast::<IShellItem2>() else { continue };
            let property = |key: &PROPERTYKEY| text(item.GetString(key)).unwrap_or_default();
            let entry = Entry {
                app: property(&PKEY_AppUserModel_ID),
                target: property(&PKEY_Link_TargetParsingPath),
                arguments: property(&PKEY_Link_Arguments),
            };
            match program_of(&entry, &computer) {
                Ok(id) => apps.push((entry, Installed { id, name, icon })),
                Err(why) => *out.entry(why).or_default() += 1,
            }
        }
    }
    Ok((once_each(apps), out))
}

/// A text Windows gives us to keep. None if it's empty.
fn owned(text: PWSTR) -> Option<String> {
    unsafe {
        let copy = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        copy.filter(|copy| !copy.trim().is_empty())
    }
}

/// What a package of the Store says about itself, by its family.
fn package(family: &str) -> Option<Package> {
    let family = HSTRING::from(family);
    let folder = unsafe {
        let (mut count, mut length) = (0, 0);
        let _ = GetPackagesByPackageFamily(&family, &mut count, None, &mut length, PWSTR::null()); // only how long they are
        if count == 0 {
            return None;
        }
        let (mut names, mut text) = (vec![PWSTR::null(); count as usize], vec![0u16; length as usize]);
        let found = GetPackagesByPackageFamily(&family, &mut count, Some(names.as_mut_ptr()), &mut length, PWSTR(text.as_mut_ptr()));
        if found != ERROR_SUCCESS {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32; // with the zero at the end
        let found = GetPackagePathByFullName(PCWSTR(names.first()?.0), &mut length, PWSTR(path.as_mut_ptr()));
        (found == ERROR_SUCCESS && length > 1).then(|| String::from_utf16_lossy(&path[..length as usize - 1]))?
    };
    let read = |file: &str| std::fs::read(Path::new(&folder).join(file)).ok().map(|text| String::from_utf8_lossy(&text).into_owned());
    Some(Package { manifest: read("AppxManifest.xml")?, game: read("MicrosoftGame.config"), folder })
}

#[cfg(test)]
mod tests {
    /// Prints them too: run with `cargo test installed -- --nocapture`
    #[test]
    fn reads_the_start_menu_of_this_computer() {
        let (apps, out) = crate::programs::with_shell(super::entries).expect("the thread").expect("the Start menu");
        for app in &apps {
            println!("{app:?}");
        }
        println!("left out: {out:?}");
        assert!(!apps.is_empty() || !out.is_empty());
        for app in &apps {
            assert!(app.id.ends_with(".exe") && app.id == app.id.to_lowercase(), "{app:?}");
            assert_eq!(apps.iter().filter(|other| other.id == app.id).count(), 1, "{app:?}");
        }
    }

    #[test]
    fn every_app_of_the_start_menu_has_a_symbol() {
        let (apps, _) = crate::programs::with_shell(super::entries).expect("the thread").expect("the Start menu");
        assert!(!apps.is_empty());
        let without: Vec<_> = apps.iter().filter_map(|app| Some((app, crate::programs::symbol_at(app.icon.clone()).err()?))).collect();
        assert!(without.is_empty(), "{without:#?}");
    }
}
