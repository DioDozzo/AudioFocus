const api = globalThis.browser ?? globalThis.chrome;

console.log("[AudioFocus] background started");

async function getFocusedTab() {
  const { focusedTabId = null } = await api.storage.session.get("focusedTabId");
  return focusedTabId;
}
async function setFocusedTab(id) {
  await api.storage.session.set({ focusedTabId: id });
}

async function getPauseOtherTabs() {
  const { pauseOtherTabs = true } = await api.storage.local.get("pauseOtherTabs");
  return pauseOtherTabs;
}

/** The tabs you can hear now. Not the ones whose video just stopped: the browser marks them for 2-3 s more. */
async function soundingTabs(exceptTabId = null) {
  const marked = (await api.tabs.query({ audible: true, muted: false })).filter((tab) => tab.id !== exceptTabId);
  const pages = await Promise.all(marked.map((tab) => askPage(tab.id)));
  return marked.filter((_, i) => pages[i] !== "stopped");
}

async function getPendingStop() {
  const { pendingStop = null } = await api.storage.session.get("pendingStop");
  return pendingStop;
}
async function setPendingStop(eventName) {
  await api.storage.session.set({ pendingStop: eventName });
}

async function getMediaTabs() {
  const { mediaTabs = [] } = await api.storage.session.get("mediaTabs");
  return mediaTabs;
}
async function addMediaTab(tabId) {
  const mediaTabs = await getMediaTabs();
  if (!mediaTabs.includes(tabId)) {
    await api.storage.session.set({ mediaTabs: [...mediaTabs, tabId] });
  }
}
async function removeMediaTab(tabId) {
  const mediaTabs = await getMediaTabs();
  await api.storage.session.set({ mediaTabs: mediaTabs.filter((id) => id !== tabId) });
}

// What we paused because something else started: { hold, tabId, frameId }. `hold` is the number of
// the order that paused it. We remember only the last sound we paused: the older ones stay paused
// for good. The queue makes one change at a time, so none gets lost.
let heldQueue = Promise.resolve();
function updateHeld(change) {
  const done = heldQueue.then(async () => {
    const { held = [] } = await api.storage.session.get("held");
    await api.storage.session.set({ held: change(held) });
  });
  heldQueue = done.catch(() => { });
  return done;
}

/** Take out the last things we paused (more than one if the same order paused them). */
async function takeLastHeld() {
  let last = [];
  await updateHeld((held) => {
    const hold = Math.max(...held.map((h) => h.hold));
    last = held.filter((h) => h.hold === hold);
    return held.filter((h) => h.hold !== hold);
  });
  return last;
}

async function sendToTabs(message, exceptTabId = null) {
  for (const tab of await api.tabs.query({})) {
    if (tab.id !== exceptTabId) api.tabs.sendMessage(tab.id, message).catch(() => { });
  }
}

// AudioFocus says a sound ended: give back the one before it, or tell the app there is none.
let heardPlaying = false;
async function resumeLast() {
  // Something may still be playing, e.g. a video you started during a call
  heardPlaying = false;
  await sendToTabs({ type: "reportPlaying" });
  await new Promise((r) => setTimeout(r, 100));
  if (heardPlaying) return;

  for (let last = await takeLastHeld(); last.length > 0; last = await takeLastHeld()) {
    const answers = await Promise.all(last.map(({ hold, tabId, frameId }) =>
      api.tabs.sendMessage(tabId, { type: "resumeVideo", hold }, { frameId }).catch(() => false)));
    if (answers.includes(true)) return; // the page reports becameAudible by itself
  }
  // A web game has no video to ask about
  sendToApp((await soundingTabs()).length > 0 ? "browser.becameAudible" : "browser.nothingToResume");
}

/** What the page says about its videos: see mediaState in content.js. Nothing also if the page isn't there anymore. */
function askPage(tabId) {
  return Promise.race([
    pageState(tabId),
    new Promise((r) => setTimeout(r, 2000)), // a page that is stuck
  ]);
}

/** Every frame of the page may answer, and the browser gives us only the first answer: so we ask for the one that counts more. */
async function pageState(tabId) {
  for (const only of ["playing", "stopped", undefined]) {
    const state = await api.tabs.sendMessage(tabId, { type: "mediaState", only }).catch(() => undefined);
    if (state) return state;
  }
}

async function checkSilence(quietTabId, closed) {
  const page = closed ? undefined : await askPage(quietTabId);
  const [stillSounding] = await soundingTabs(quietTabId);
  if (stillSounding) {
    // The tab we followed is gone: its video won't tell us anything, the other one will
    if (!page && quietTabId === (await getFocusedTab())) await setFocusedTab(stillSounding.id);
    return;
  }

  const pendingStop = await getPendingStop();
  if (pendingStop) {
    await setPendingStop(null);
    sendToApp(pendingStop);
    return;
  }

  if (closed) {
    sendToApp("browser.mediaPausedByUser");
    return;
  }
  if (page === "playing" || page === "stopped") return; // a silent scene, or the page already told us
  if (!page && (await getMediaTabs()).includes(quietTabId)) {
    // Its video is gone with the page: you left it, like when you close the tab
    await removeMediaTab(quietTabId);
    sendToApp("browser.mediaPausedByUser");
  } else {
    sendToApp("browser.mediaEnded"); // e.g. a game
  }
}

api.runtime.onMessage.addListener((message, sender) => {
  handleMessage(message, sender);
});
api.tabs.onRemoved.addListener(async (closedTabId) => {
  await removeMediaTab(closedTabId);
  await updateHeld((held) => held.filter((h) => h.tabId !== closedTabId));
  await checkSilence(closedTabId, true);
});
api.tabs.onUpdated.addListener(
  async (tabId, changeInfo, tab) => {
    // Arc/Chrome don't accept a filter on this event, so we filter here
    if (!("audible" in changeInfo) && !("mutedInfo" in changeInfo)) return;
    console.log("[AudioFocus] tab", tabId, "changed:", changeInfo,
      "→ audible:", tab.audible, "muted:", tab.mutedInfo.muted);
    if ("mutedInfo" in changeInfo) {
      await tabMuted(tab);
    } else if (tab.mutedInfo.muted) {
      return; // it couldn't be heard anyway
    } else if (tab.audible) {
      await setPendingStop(null);
      sendToApp("browser.becameAudible");
      // It isn't its video, e.g. a game in the page you opened after it: its silence won't be the video's
      if ((await askPage(tabId)) !== "playing") await removeMediaTab(tabId);
    } else {
      await checkSilence(tabId, false);
    }
  }
);

// Is AudioFocus open and switched on? A promise: when the browser wakes us up, the answer comes a moment later.
let appOn = Promise.resolve(false);
let answerAppOn = () => { };

/** You muted a tab with the browser's own icon, or gave it back its sound: the same as doing it in the player. */
async function tabMuted(tab) {
  if (!tab.mutedInfo.muted) {
    // Firefox marks it as sounding only a moment later, so we ask the page
    if ((await askPage(tab.id)) === "playing") await soundStarted(tab.id, "browser.mediaUnmuted");
    else if (tab.audible) sendToApp("browser.becameAudible"); // e.g. a game
    return;
  }
  // In a silent scene the browser says the tab is quiet, and for 2-3 s after a pause that it sounds: the page knows better
  const page = await askPage(tab.id);
  if (page !== "playing" && (page === "stopped" || !tab.audible)) return;
  if ((await soundingTabs(tab.id)).length === 0) sendToApp("browser.mediaMuted");
  else if (tab.id === (await getFocusedTab())) await setPendingStop("browser.mediaMuted");
}

/** An update of AudioFocus on Windows also closes the bridge. We open it again, so a video that plays goes on being
 * followed: not at once, because while its file is being replaced the bridge can't be open. When it closes again right
 * away AudioFocus isn't there anymore: two tries, then only at the next event. */
const REOPEN_MS = 10000;
const WORKED_MS = 60000;
let reopened = 0;

let port = null;
getPort(); // open the bridge right away, so AudioFocus can reach us

function getPort() {
  if (!port) {
    appOn = new Promise((r) => (answerAppOn = r));
    setTimeout(answerAppOn, 2000, false);
    const openedAt = Date.now();
    const p = api.runtime.connectNative("audiofocus");
    p.onMessage.addListener(handleAppMessage);
    p.onDisconnect.addListener(() => {
      console.error("[AudioFocus] bridge closed:", p.error ?? api.runtime.lastError);
      if (port !== p) return;
      port = null;
      answerAppOn(false);
      appOn = Promise.resolve(false);
      if (Date.now() - openedAt >= WORKED_MS) reopened = 0;
      if (reopened++ < 2) setTimeout(getPort, REOPEN_MS);
    });
    port = p;
    // So the AudioFocus settings window can show which version this browser has
    p.postMessage({ event: "browser.hello", version: api.runtime.getManifest().version });
  }
  return port;
}

/** `hold`: the number of the order, when a video starts or one was paused. */
function sendToApp(eventName, hold) {
  getPort().postMessage({ event: eventName, hold });
}

// Messages from AudioFocus:
// - enabled: it's open and switched on, or not (when it's closed the bridge says so). Without it we pause nothing.
// - pauseVideo: you started the music yourself, so the videos stay paused.
//   With forApp, a listed app started (a call, a film, a voice message) or a video in another browser: they
//   play again later. `hold` is the number of the order, the same for all browsers.
// - reportPlaying: does a video still play here?
// - resumeVideo: a sound ended, play again the one before it. `hold`: the oldest order that may come back. What we
//   paused before that stays paused: another browser has the last one, or it was too long ago.
// - forgetVideo: leave everything paused
async function handleAppMessage(message) {
  console.log("[AudioFocus] from app:", message);
  if (message?.type === "enabled") {
    answerAppOn(message.on);
    appOn = Promise.resolve(message.on);
    if (!message.on) await handleAppMessage({ type: "forgetVideo" }); // nothing to resume by surprise later
  } else if (message?.type === "pauseVideo" && message.forApp) {
    const { hold = Date.now() } = message;
    if (message.hold && hold <= myOrder) return;
    await sendToTabs({ type: "pauseVideo", hold });
  } else if (message?.type === "pauseVideo" || message?.type === "forgetVideo") {
    await updateHeld(() => []);
    await sendToTabs({ type: message.type });
  } else if (message?.type === "resumeVideo") {
    const { hold: lastHold = 0 } = message;
    await updateHeld((held) => held.filter((h) => h.hold >= lastHold));
    await resumeLast();
  } else if (message?.type === "reportPlaying") {
    await sendToTabs({ type: "reportPlaying" });
  }
}

/**
 * The order of our last video that started. The app passes every order to every browser, so ours come back to us too,
 * and one of another browser may come late: only a sound newer than our last video pauses it.
 */
let myOrder = 0;

/** A video you can hear starts in this tab: from now on it's the tab we follow, and the others stop. */
async function soundStarted(tabId, eventName) {
  await addMediaTab(tabId);
  await setFocusedTab(tabId);
  await setPendingStop(null);
  // It plays again, so there is nothing to give back in this tab
  await updateHeld((held) => held.filter((h) => h.tabId !== tabId));
  const hold = (myOrder = Date.now());
  sendToApp(eventName, hold); // first, so the music stops at once; the app also tells the other browsers
  if ((await getPauseOtherTabs()) && (await appOn)) await sendToTabs({ type: "pauseVideo", hold }, tabId);
}

async function handleMessage(message, sender) {
  if (message?.type === "held") {
    const { hold, audible } = message;
    const entry = { hold, tabId: sender.tab.id, frameId: sender.frameId };
    // A muted video isn't a sound: it doesn't make us forget the last one
    const canBeHeard = audible && !sender.tab.mutedInfo?.muted;
    await updateHeld((held) => [...held.filter((h) => !canBeHeard || h.hold >= hold), entry]);
    if (canBeHeard) sendToApp("browser.videoHeld", hold); // the app forgets the music it paused before
    return;
  }
  if (message?.type === "stillPlaying") {
    if (sender.tab.mutedInfo?.muted) return;
    heardPlaying = true;
    sendToApp("browser.becameAudible"); // so the music doesn't start over it
    return;
  }
  if (message?.type !== "arbiterEvent") return;

  const tabId = sender.tab?.id;
  console.log("[AudioFocus] from page:", message.event);

  if (message.event === "browser.becameAudible" || message.event === "browser.mediaUnmuted") {
    // In a muted tab you don't hear it: it starts for us when you give the tab its sound back
    if (!sender.tab.mutedInfo?.muted) await soundStarted(tabId, message.event);
    return;
  }
  if (tabId !== (await getFocusedTab())) {
    console.log("[AudioFocus] ignore (not focused):", message.event, tabId);
    return;
  }

  const stopEvents = ["browser.mediaPausedByUser", "browser.mediaEnded", "browser.mediaMuted"];
  if (stopEvents.includes(message.event) && (await soundingTabs(tabId)).length > 0) {
    await setPendingStop(message.event);
    console.log("[AudioFocus] hold (another tab still playing):", message.event);
    return;
  }
  sendToApp(message.event);
}