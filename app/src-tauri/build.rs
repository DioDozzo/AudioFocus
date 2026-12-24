fn main() {
    // Volume per app and mute detection need CATapDescription, an Objective-C class; the programs
    // that keep the screen on come as Objective-C dictionaries, and the sliders in the menu are AppKit
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/volume_tap.m");
        println!("cargo:rerun-if-changed=src/programs.m");
        println!("cargo:rerun-if-changed=src/volume_menu.m");
        println!("cargo:rerun-if-changed=src/login_item.m");
        println!("cargo:rerun-if-changed=src/app_glyph.m");
        println!("cargo:rerun-if-changed=src/trackpad.m");
        println!("cargo:rerun-if-changed=src/glass.m");
        println!("cargo:rerun-if-changed=src/music/announcements.m");
        println!("cargo:rerun-if-changed=src/notify.m");
        cc::Build::new()
            .file("src/volume_tap.m")
            .file("src/programs.m")
            .file("src/volume_menu.m")
            .file("src/login_item.m")
            .file("src/app_glyph.m")
            .file("src/trackpad.m")
            .file("src/glass.m")
            .file("src/music/announcements.m")
            .file("src/notify.m")
            .flag("-fobjc-arc")
            .flag("-Wno-unguarded-availability-new") // checked at run time with respondsToSelector
            .compile("audiofocus_volume_tap");
        println!("cargo:rustc-link-lib=framework=CoreAudio");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=IOKit");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=framework=ServiceManagement");
        println!("cargo:rustc-link-lib=framework=UserNotifications");
        println!("cargo:rustc-link-lib=framework=Security");

        // macOS's own play and pause, for films without AppleScript: a library apart, because only
        // Apple's /usr/bin/perl may load it and get an answer (films/system.rs)
        println!("cargo:rerun-if-changed=src/films/system.m");
        let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("system.dylib");
        let status = cc::Build::new()
            .get_compiler()
            .to_command()
            .args(["-dynamiclib", "-fobjc-arc", "-framework", "AppKit"])
            .args(["-install_name", "system.dylib"]) // or it keeps the whole path of the folder it's built in
            .args(["src/films/system.m", "-o"])
            .arg(&out)
            .status()
            .expect("compiler");
        assert!(status.success(), "src/films/system.m didn't compile");
    }
    tauri_build::build()
}
