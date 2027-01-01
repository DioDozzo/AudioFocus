// Every text of the settings window, in one place: another language is another block like `en`.
// Write for someone who opens AudioFocus for the first time and doesn't know what it does.
export const en = {
  title: "AudioFocus",
  subtitle: "One sound at a time",

  general: "General",
  generalAbout: "One sound at a time: a video pauses your music, and when it ends your music starts again.",
  timing: "Timing",
  comingBack: "When the sound comes back",
  on: "On",
  off: "Off",
  enabled: "Enabled",
  enabledHelp: "Start a video and your music pauses by itself. Off: nothing pauses by itself, but you can still change the volume of each app.",
  openAtLogin: "Open at login",
  openAtLoginHelp: "AudioFocus opens by itself when you turn on your computer. Off: you open it each time.",
  resumeMedia: "Resume media",
  resumeMediaHelp: "You play a video over your music, or music over a video: when you stop it or it ends, what was playing before starts again. Off: it stays paused.",
  pauseOnRing: "On incoming call → pause music",
  pauseOnRingHelp: "WhatsApp rings: your music pauses while you decide, and starts again if you decline. Off: it pauses only when you answer.",
  resumeAfterPause: "Resume after pause",
  resumeAfterPauseHelp: "Your music waits this long after a paused video, a call or a voice message.",
  afterVideoEnds: "Wait after video ends",
  afterVideoEndsHelp: "Your music waits this long, in case another video starts.",
  forgetAfter: "Forget paused music after",
  forgetAfterHelp: "AudioFocus paused your music or a video longer ago than this: it doesn't start it again by surprise. Never: it starts again however long it has been.",
  forgetAfterChoices: [[15, "15 min"], [30, "30 min"], [60, "1 hour"], [0, "Never"]] as [minutes: number, name: string][],
  fadeIn: "Fade in when music resumes",
  fadeInHelp: "The music starts quietly and gets louder, instead of starting at full volume.",
  resumeOnMute: "On video mute → resume music",
  resumeOnMuteHelp: "You mute a video: your music starts again, as if you had paused the video.",
  resumePrevious: "On music pause → resume previous music app",
  resumePreviousHelp: "Spotify stopped because you started Apple Music? It plays again when you pause Apple Music.",
  appearance: "Appearance",
  theme: "Theme",
  themeHelp: "The colors of this window. System: dark or light, like the rest of your computer.",
  themeName: { system: "System", dark: "Dark", light: "Light", vinyl: "Vinyl" } as Record<string, string>,
  transparency: "Transparency",
  transparencyHelp: "How much you see of what is behind this window.",
  textSize: "Text size",
  textSizeHelp: "How big the words in this window are. The longest mark is the text size of your computer.",
  textSizeSample: "Resume media",
  textSizeSampleHelp: "When the video ends, your music starts again by itself.",
  layout: "Layout",
  layoutHelp: "How this window looks: a few tabs, or everything on one page in two columns.",
  layoutHelpWindows: "How this window looks: a menu on the left, or everything on one page in two columns.",
  layoutTabs: "Tabs",
  layoutMenu: "Menu",
  layoutColumns: "Two columns",
  delay: { Instant: "Instant", Short: "2 s", Medium: "4 s", Long: "8 s" } as Record<string, string>,

  apps: "Apps",
  appsHelp: "Choose which apps AudioFocus follows. For example, a call on Discord pauses Spotify, and when the call ends Spotify starts again.",
  role: {
    music: "Pauses for other sounds, then starts again",
    sound: "All its sounds pause music and videos",
    call: "Its videos and calls pause music and videos",
    filmForCalls: "Pauses for voice messages and calls, then starts again",
  } as Record<string, string>,
  musicRefused: (name: string) => `AudioFocus isn't allowed to pause ${name}, so it plays over your videos and calls. Turn on ${name} under AudioFocus in System Settings.`,
  filmRefused: (name: string) => `AudioFocus isn't allowed to pause ${name}, so it plays over your music and calls. Turn on ${name} under AudioFocus in System Settings.`,
  openSystemSettings: "Open System Settings",
  yourApps: "Your apps",
  edit: "Edit",
  done: "Done",
  add: "Add",
  addTitle: "Add an app",
  addAppHelp: "Is an app missing? Play something in it and it shows up here.",
  addAppHelpWindows: "Is an app missing? Choose it from the installed ones. If it isn't there, play something in it and it shows up here.",
  showInstalled: "Show installed apps",
  hideInstalled: "Hide installed apps",
  remove: "Remove",

  devices: "Audio devices",
  speakers: "Speakers",
  microphone: "Microphone",
  noDevice: "None",

  sound: "Sound",
  volume: "Volume",
  volumeHelp: "Make one app quieter than the others. AudioFocus has to handle its sound, so your computer asks once for your permission.",
  volumeHelpWindows: "Make one app quieter than the others. For example, lower Spotify and leave a call as it is. The Windows volume mixer shows the same volumes.",
  noPlaying: "No app is playing right now.",
  purpleDot: "A purple dot in the menu bar means AudioFocus is handling an app's sound, for example to make it quieter.",
  systemSoundsHelp: "The alerts of your computer, not your apps",
  notPlaying: "Not playing now",

  // The small window that opens from the icon on Windows
  system: "System",
  settings: "Settings…",
  quit: "Quit",

  browsers: "Browser extensions",
  getExtension: "Get extension",
  getExtensionTitle: (store: string) => `Opens the AudioFocus extension on ${store}`,
  browsersHelp: (count: number) =>
    `To pause videos in a browser, AudioFocus needs its extension there. It works with these ${{ 3: "three", 4: "four" }[count] ?? count} browsers.`,
  notConnected: "No extension seen yet. If you have it, open this browser.",
  extensionConnected: (version: string | null) => (version ? `Extension ${version}, connected` : "Extension connected"),
  extensionClosed: (version: string) => (version ? `Extension ${version}, installed. Not connected right now.` : "Extension installed. Not connected right now."),
  notInstalled: "Not on this computer.",
  browsersFirst: "Do you watch videos in a browser?",
  browsersFirstHelp: (names: string[]) =>
    `Add the AudioFocus extension to it, and your music pauses for those videos too. It works with ${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}.`,
  browsersShow: "Show browsers",

  version: "Version",
  update: "Update",
  // The same as `line` in update.rs
  updateLine: (version: string) => `Update to ${version}`,
  updating: (percent: number | null) => (percent === null ? "Updating…" : `Updating… ${percent}%`),
  updateTitle: (version: string, mine: string) => `Downloads AudioFocus ${version}, then closes and opens again. You have ${mine}.`,
  updateFailed: {
    download: (version: string, mine: string) =>
      `AudioFocus ${version} couldn't be downloaded, so you still have ${mine}. Check your internet connection and press Update again, or download it yourself.`,
    "not-ours": (version: string, mine: string) =>
      `The file that arrived isn't the original AudioFocus ${version}, so it wasn't installed and you still have ${mine}. Press Update again, or download it yourself.`,
    install: (version: string, mine: string) =>
      `AudioFocus ${version} couldn't be installed, so you still have ${mine}. Download it yourself and install it like the first time.`,
    installMac: (version: string, mine: string) =>
      `AudioFocus ${version} couldn't be installed, so you still have ${mine}. Check that AudioFocus is in your Applications folder and press Update again, or download it yourself.`,
  },
  downloadPage: "Download page",

  help: "Help",
  feedbackRow: "Something doesn't work?",
  feedbackRowHelp: "Write what happened, or send an idea for AudioFocus.",
  openSource: "Open source · GPL-3.0",
  openSourceTitle: "Opens the code of AudioFocus in your browser",
  feedback: "Feedback",
  feedbackAbout: "Something doesn't work, or you have an idea? Write an email: the version of AudioFocus and of your computer are already in it.",
  writeEmail: "Write an email",
  logAbout: "The log lists the apps that played sound and what AudioFocus did, with the time. Attach it to the email if something went wrong.",
  showLog: "Show log",
  noEmailProgram: "No email program?",
  copyAddress: "Copy address",
  copied: "Copied",
  close: "Close",
  emailFailed: "No email program opened. Copy the address, and write from the email you use.",
  emailSubject: (version: string) => `Problem with AudioFocus ${version}`,
  emailBody: (version: string, system: string, log: string) => `What were you doing?


What happened?


What did you expect to happen?


What time was it? (it helps to find the moment in the log)


Please attach the log: in the AudioFocus settings, open Feedback, press "Show log" and drag the file log.txt into this email. It lists the apps that played sound and what AudioFocus did, with the time.

---
AudioFocus ${version}
${system}
Log: ${log}
`,
};

export type Strings = typeof en;
export const t: Strings = en;
