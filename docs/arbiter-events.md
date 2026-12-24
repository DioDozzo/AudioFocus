# Events and rules

How a sound becomes a pause. The code is the source of truth: `events.rs`, `grace.rs` and `state.rs` in
`app/src-tauri/src`, `background.js` and `content.js` in `extension`.

```
web page ─ content.js ─ background.js ─ bridge ─┐
other apps ─ sound_sources (Core Audio) ────────┼─ events.rs ─ grace.rs ─ pause / resume
Spotify, Apple Music ─ music (announcements) ───┘
```

Films in QuickTime and TV (`films/`) are paused and played again like the music, with AppleScript. Prime Video,
once you add it, only for a voice message or a call, with macOS's own pause: that goes to the last player, so it's
sent only while that's Prime Video. If Prime Video plays on for 9 s after it, the log says so, AudioFocus stops
using it until it restarts, and a notification tells you, once for each version of macOS. Other video apps are never paused, and their volume isn't lowered.

An app may be slow to answer. A pause that gets no answer in 3 s is tried again in the background (`pausing.rs`), as
long as the sound that wanted it goes on. The first time, macOS asks you whether AudioFocus may control the app: the
request waits for you (`consent.rs`), and after "Allow" the pause goes through in the same way. If you said no, the app
plays on, nothing is remembered, and the settings show it.

The bridge is the app's own program, started by the browser (native messaging). It stays open as long as the browser
and connects again by itself when AudioFocus is closed and reopened.

## Rules

1. The last sound that started wins: it pauses music and videos.
2. Only the **last** sound we paused comes back: a video, a music app or a film. Older ones stay paused.
3. What you paused stays paused, a film in an app too: before pausing one we check that it plays. Tabs are never muted, browser games and browser calls never paused.
4. Nothing comes back while another sound that started after it is still playing.
5. During a call nothing comes back. What the call itself paused returns when it ends.
6. What was paused longer ago than "Forget paused music after" stays paused: music, a film or a video in a browser.
7. "Pause other tabs" is about the tabs of one browser. Between browsers the app decides, as between two apps: a video
   that starts in Chrome pauses the one in Firefox, which comes back with these same rules. A web game doesn't.
8. With AudioFocus off or closed, the extension pauses nothing.
9. An app that goes quiet for less than 30 seconds isn't a new sound, unless it was reopened or something else started.

## Extension → app

| Event | When | The app |
|---|---|---|
| `browser.hello` | the bridge opens (with the extension's version) | shows the browser in the settings |
| `browser.becameAudible`, `browser.mediaUnmuted` | a video or a web game can be heard | pauses the music; if it's a video, also the ones in the other browsers |
| `browser.mediaPausedByUser` | you paused it, closed the tab or opened another page in it | resumes after "Resume after pause" |
| `browser.mediaEnded` | it ended | resumes after "Wait after video ends" |
| `browser.mediaMuted` | you muted it, in its player or with the tab's icon | resumes the music, if the option is on |
| `browser.videoHeld` | a page paused a video because we asked | forgets the music it paused before |
| `browser.nothingToResume` | answer to `resumeVideo` | resumes the music instead |

A video that starts carries a number, `hold` (the time in milliseconds). The app passes it to every browser with
`pauseVideo`, and `browser.videoHeld` says which order paused a video: so only what the last order paused comes back. A browser ignores the orders that aren't newer
than its own last video: they are its own, or they come late.

The browser marks a tab as sounding for 2-3 s after its sound stops. So before trusting that mark the extension asks the
page (`mediaState`): it answers "playing", "stopped", "other" (its videos stopped long ago: it's something else, e.g. a
game) or nothing, when the video went away with its page.

Leaving a call on a website is something you do, like pausing a video: `browser.mediaPausedByUser`, so "Resume after
pause". The short sound that many sites play when you leave (10 s at most after the voices stop) is part of it, not a video
that ended. Chromium sends no event when a site only closes the connection, and the voices go on "playing" streams that are
over: during a call, and only then, the page looks every second.

## App → extension

| Message | When |
|---|---|
| `enabled` | when the extension connects and when you switch AudioFocus on or off; the bridge says it's off when AudioFocus is closed |
| `pauseVideo` | you started the music: the videos stay paused |
| `pauseVideo` with `forApp` | a call, another app or a video in another browser started: the videos may come back |
| `reportPlaying` | before `resumeVideo`, with more than one browser: does a video still play? |
| `resumeVideo` | a sound ended: play the last video we paused. With the oldest order that may come back: a video paused before it, or too long ago, stays paused |
| `forgetVideo` | leave everything paused |

A browser that crashes, or that you quit, says nothing. If a video was playing in it when its bridge closed, 3 s later
it's as if you had paused that video: "Resume after pause", then the browsers are asked. If only its extension was updated,
it has connected again and says that the video goes on. Connecting again isn't enough: macOS's Force Quit closes the
extension first, and the browser starts it again just before it closes too.

## Other apps

`sound_sources` looks every 100 ms at what the listed apps do: a **call** uses the microphone, a **video** sends sound
and keeps the screen on. For apps added while they played something else (a game, a podcast), every sound counts.

| It stops because | Wait |
|---|---|
| the call ended, the app was muted, the sound lasted under 5 minutes | "Resume after pause" |
| the sound lasted longer, or every sound of that app counts | "Wait after video ends" |

A paused film lets the screen go after 2 s, and goes on sending sound, only zeros, for 7-8 s or longer. With the audio
permission we hear the zeros. Without it, a video that left the screen 10 s ago is over, unless the app says that it
plays: QuickTime can say it, also while it's hidden. When a film is over we stop listening to the app; the screen, or the
app's answer, tells when it plays again.
