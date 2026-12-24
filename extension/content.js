const api = globalThis.browser ?? globalThis.chrome;

console.log("[AudioFocus] content script loaded");

const mediaPausedByExtension = new WeakSet();
// Element → the order that paused it because something else started (another tab, another app): it
// plays again when the background asks for that order.
const held = new Map();

// What we told the background, so it can ask us about the silence of the tab
const sounding = new Set(); // elements that can be heard, for as long as we said nothing about their end
let stoppedAt = null; // when the last one stopped

function isAudible(el) {
  return !el.muted && el.volume > 0;
}

function emit(eventName, el) {
  if (eventName === "browser.becameAudible" || eventName === "browser.mediaUnmuted") {
    sounding.add(el);
    if (isLive(el)) watchCall();
  } else stopped(el);
  console.log("[AudioFocus] event:", eventName);
  api.runtime.sendMessage({
    type: "arbiterEvent",
    event: eventName,
  });
}

function stopped(el) {
  if (!sounding.delete(el)) return;
  stoppedAt = Date.now();
  if (isLive(el) || heardVoices.has(el)) voiceStoppedAt = stoppedAt;
}

// Leaving a call is something you do, like pausing a video. Many sites then play a short sound: it's still the end of
// the call, not a video after which another one may start.
const GOODBYE = 10_000;
let voiceStoppedAt = -Infinity;

// Not a mark on the element: it would still be there when the extension is updated with the page open, and the new
// copy of this script would leave the video alone.
const attached = new WeakSet();
// The ones that play. A site can move its video out of the page, into a picture-in-picture window.
const playing = new Set();

function attachToMedia(el) {
  if (attached.has(el)) return;
  attached.add(el);

  let wasAudible = isAudible(el);
  if (!el.paused) {
    // It started before us, e.g. by itself while the page was loading. Unless its "play" is still coming.
    playing.add(el);
    setTimeout(() => {
      if (!el.paused && isAudible(el) && !sounding.has(el)) emit("browser.becameAudible", el);
    }, 500);
  }

  el.addEventListener("play", () => {
    playing.add(el);
    if (!el.paused) held.delete(el); // playing again: nothing left to resume
    if (isAudible(el)) emit("browser.becameAudible", el);
    else emit("browser.mediaStartedMuted", el);
    wasAudible = isAudible(el);
  });

  el.addEventListener("pause", () => {
    if (el.paused) playing.delete(el);
    if (el.ended) return;

    if (mediaPausedByExtension.has(el)) {
      console.log("[AudioFocus] paused by extension");
      mediaPausedByExtension.delete(el);
      return;
    }

    emit("browser.mediaPausedByUser", el)
  });

  el.addEventListener("ended", () => {
    const leftCall = isLive(el) || Date.now() - voiceStoppedAt < GOODBYE;
    emit(leftCall ? "browser.mediaPausedByUser" : "browser.mediaEnded", el);
  });

  el.addEventListener("volumechange", () => {
    const nowAudible = isAudible(el);
    if (wasAudible && !nowAudible) emit("browser.mediaMuted", el);
    if (!wasAudible && nowAudible && !el.paused) emit("browser.mediaUnmuted", el);
    wasAudible = nowAudible;
  });
}

api.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (message.type === "pauseVideo") pauseMedia(message.hold);
  if (message.type === "resumeVideo") sendResponse(resumeMedia(message.hold));
  if (message.type === "forgetVideo") held.clear();
  if (message.type === "reportPlaying" && isPlaying()) {
    api.runtime.sendMessage({ type: "stillPlaying" });
  }
  if (message.type === "mediaState") {
    const state = mediaState();
    // No answer from this frame: another one may have it
    if (state && (!message.only || state === message.only)) sendResponse(state);
  }
});

function allMedia() {
  return [...new Set([...document.querySelectorAll("video, audio"), ...playing])];
}

// The voices of a call, or anything else sent live: paused, you would miss it. `srcObject` can also hold a
// normal video, which has no tracks.
function isLive(el) {
  return typeof el.srcObject?.getTracks === "function";
}

function isPlaying() {
  return allMedia().some((el) => !el.paused && isAudible(el) && !callEnded(el));
}

// Voices we have heard. A stream can start empty: that's not the end.
const heardVoices = new WeakSet();

// When you leave a call the browser sends no event, and the element goes on "playing" streams that are over.
function callEnded(el) {
  if (!isLive(el)) return false;
  const tracks = el.srcObject.getTracks();
  if (tracks.some((track) => track.readyState === "live")) {
    heardVoices.add(el);
    return false;
  }
  return tracks.length > 0 || heardVoices.has(el);
}

// So during a call, and only then, we look every second.
let callWatch = null;
function watchCall() {
  callWatch ??= setInterval(() => {
    const voices = [...sounding].filter((el) => isLive(el) || heardVoices.has(el));
    const over = voices.filter((el) => el.paused || callEnded(el));
    if (over.length === voices.length) {
      clearInterval(callWatch);
      callWatch = null;
    }
    over.forEach(stopped);
    // Somebody else left, or a video plays next to it: this page can still be heard
    if (over.length > 0 && !isPlaying()) emit("browser.mediaPausedByUser", over[0]);
  }, 1000);
}

// The browser goes on showing the speaker on a tab for 2-3 s after its sound stops
const SPEAKER_LAG = 5000;

// "playing", "stopped" just now, or "other": our videos stopped long ago, so a sound of this tab is something
// else, e.g. a game. Nothing if there never was one, or if it went away without saying so.
function mediaState() {
  if (isPlaying()) return "playing";
  if (sounding.size > 0 || stoppedAt === null) return undefined;
  return Date.now() - stoppedAt < SPEAKER_LAG ? "stopped" : "other";
}

// `hold`: the number of this order, to resume later. Without it, forget everything:
// the user chose the music, so these videos stay paused.
function pauseMedia(hold) {
  if (!hold) held.clear();
  const toPause = allMedia().filter((el) => !el.paused && !isLive(el));
  for (const el of toPause) {
    mediaPausedByExtension.add(el);
    if (hold) held.set(el, hold);
    stopped(el);
    el.pause();
  }
  if (hold && toPause.length > 0) {
    api.runtime.sendMessage({ type: "held", hold, audible: toPause.some(isAudible) });
  }
}

// True if something can be heard.
function resumeMedia(hold) {
  let resumed = false;
  for (const [el, order] of [...held]) {
    if (order !== hold) continue;
    held.delete(el);
    if (!el.isConnected || !el.paused || el.ended) continue;
    el.play().catch((err) => console.log("[AudioFocus] can't resume:", err));
    if (isAudible(el)) resumed = true;
  }
  return resumed;
}

function scan() {
  document.querySelectorAll("video, audio").forEach((el) => {
    attachToMedia(el);
  });
}

scan();
const observer = new MutationObserver(() => {
  scan();
});

observer.observe(document.documentElement, {
  childList: true,
  subtree: true,
});