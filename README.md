<img src=".github/logo.png" width="96" alt="">

# AudioFocus

**One sound at a time, on Mac and Windows.** AudioFocus pauses your music when a video, voice message, call or film
starts, and resumes it afterwards.

[Download](https://github.com/DioDozzo/AudioFocus/releases/latest) · [Website](https://audiofocus.tinaz.space) ·
[Privacy](https://audiofocus.tinaz.space/privacy.html) · [Report a problem](mailto:feedback@tinaz.space)

## What it does

- **Just press play.** A video is on and you start a song? The video pauses. It works between two videos too.
- **It picks up where it stopped.** The video ends, and your song goes on from the same second.
- **Pick up without rushing.** WhatsApp rings, and AudioFocus pauses your music or video for you. It starts again when
  you hang up, or if you decline.
- **Your pause stays yours.** You paused your music, then watched a video? Your music stays paused until you want it
  back.
- **Each app at its own volume.** Turn your game down and leave your friends on Discord as they are. On a Mac, this
  needs macOS 26 or later.

## What it works with

| | |
|---|---|
| Computers | Mac with an Apple chip (M1 or later), Windows 10 and 11 |
| Music | Spotify, Apple Music, and on Windows also Amazon Music, Deezer and TIDAL |
| Videos in the browser | Firefox, Chrome, Edge and Arc, with the AudioFocus extension |
| Calls and voice messages | WhatsApp, Discord |
| Films | QuickTime and TV on a Mac, Movies & TV, Media Player and PotPlayer on Windows |
| Games and other apps | you add them in the settings |

Macs with an Intel processor and Safari aren't supported.

## Install it

Mac and Windows ask you to confirm apps from developers they don't know yet. AudioFocus is an independent project, so
they ask you once.

**On a Mac**

1. [Download AudioFocus](https://github.com/DioDozzo/AudioFocus/releases/latest), open the file and drag AudioFocus to
   the Applications folder.
2. Open it. macOS says it can't verify the app: press **Done**.
3. Go to System Settings, then Privacy & Security. At the bottom of the page press **Open Anyway**.
4. That's it. The icon is at the top right, in the menu bar.

**On Windows**

1. [Download AudioFocus](https://github.com/DioDozzo/AudioFocus/releases/latest) and open the file.
2. Windows shows "Windows protected your PC": press **More info**, then **Run anyway**.
3. Follow the installation to the end.
4. That's it. The icon is at the bottom right, next to the clock.

**For videos in your browser**, add the AudioFocus extension to Firefox, Chrome, Edge or Arc:
[Firefox Add-ons](https://addons.mozilla.org/firefox/addon/audiofocus/) ·
[Chrome Web Store](https://chromewebstore.google.com/detail/audiofocus/jgleneipefeofljhhomadooabhlipmlf) (also for Arc) ·
[Microsoft Edge Add-ons](https://microsoftedge.microsoft.com/addons/detail/audiofocus/ehdolakgddfegbkplblemahkmgdfapkh).

### Check that your copy for Mac is the original

Paste this command in Terminal:

```
codesign --verify --strict /Applications/AudioFocus.app && codesign -d --extract-certificates=/tmp/audiofocus- /Applications/AudioFocus.app && shasum -a 256 /tmp/audiofocus-0
```

The last line must start with the fingerprint of the certificate:

```
2c938e06e0dbc297af00ba85cd4a96431d43b73c8fabdb641eb212eff7b96a1a
```

## Privacy

What you listen to stays on your computer. The [privacy page](https://audiofocus.tinaz.space/privacy.html) explains everything, in plain words.

## For developers

You need [Node.js](https://nodejs.org), [Rust](https://rustup.rs) and
[what Tauri needs](https://v2.tauri.app/start/prerequisites/).

```
cd app && npm install && npm run tauri dev   # start the app
node extension/build.mjs                     # make the extensions in extension/dist
cd app/src-tauri && cargo test               # the app's tests
```

- `app/`: the app (Tauri 2, Rust, TypeScript)
- `extension/`: the browser extension, the same one for every browser
- [docs/arbiter-events.md](docs/arbiter-events.md): the messages between app and extension, and the rules

## Contributing

For now AudioFocus doesn't take contributions of code. Problems and ideas are welcome: write to
[feedback@tinaz.space](mailto:feedback@tinaz.space), or use Feedback in the settings of the app.

## License

Copyright © 2026 Tina. AudioFocus is open source under the [GPL-3.0 license](LICENSE): you can use it, change it and
share it. If you share a copy, changed or not, keep it under the same license, with its code.

The components it's made of have their own licenses, listed in the `licenses` folder inside the app. The names and logos
of other apps belong to their owners.
