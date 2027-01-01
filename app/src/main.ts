// The settings window. It asks AudioFocus for everything (get_view) and draws it again whenever
// AudioFocus says something changed, also when you change it from the menu bar.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { t } from "./strings";
import { contrast, contrastIsDark } from "./contrast";
import type { Update } from "./update";

type Role = "music" | "sound" | "call";
interface App { id: string; name: string; role: Role; enabled: boolean; added: boolean; film: boolean; only_for_apps: boolean }
interface Browser { name: string; version: string | null }
interface View {
  options: Record<string, boolean | string | number>;
  glass: boolean;
  transparency: number;
  text_size: number;
  computer_text_size: number;
  solid: Record<string, [from: number, to: number]>;
  resume_choices: string[];
  ends_choices: string[];
  apps: App[];
  supported_browsers: string[];
  refused: string[];
  browsers: Browser[];
  other_browsers: [name: string, installed: boolean, version: string | null, store: string | null][];
  first_start: boolean;
  version: string;
  update: Update | null;
  system_mixer: boolean;
  purple_dot: boolean;
}
/** `id`: a number on the Mac, a text on Windows */
interface Device { id: number | string; name: string; output: boolean; input: boolean; default_output: boolean; default_input: boolean }
/** `installed`: only found on this computer, not heard. Never on the Mac */
interface Candidate { id: string; name: string; role: Role; installed: boolean }
interface MixerApp { id: string; name: string; volume: number; playing: boolean; error: string | null }

const root = document.querySelector<HTMLElement>("#app")!;
let view: View;
let devices: Device[] = [];
let editing = false; // "Edit" pressed: every app has its −
let tab = "general";
// The apps you can add. They stay until AudioFocus quits (closing the window only
// hides it): an app that goes quiet doesn't disappear just when you want to press its +
const candidates = new Map<string, Candidate>();
let showInstalled = false; // the installed apps, under the ones that played
let error = "";
const mixer = new Map<string, MixerApp>();
/** The window is only hidden, and goes on hearing "changed". AudioFocus says when it shows it: `document.hidden` is false
 *  also for a window never opened yet, and one on screen may not have the focus. */
let windowClosed = true;
let dragging = false;

/** Build an element: el("div", { class: "row" }, child, "text"). */
function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Record<string, unknown> = {},
  ...children: (Node | string | null | false)[]
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value as EventListener);
    else if (key === "class") node.className = String(value);
    else if (key.startsWith("data-") || key === "role") node.setAttribute(key, String(value));
    else (node as unknown as Record<string, unknown>)[key] = value;
  }
  for (const child of children) if (child) node.append(child);
  return node;
}

async function act(command: string, args: Record<string, unknown>) {
  try {
    error = "";
    await invoke(command, args);
  } catch (e) {
    error = String(e);
  }
  await refresh();
}

/** A row folds away, or opens up, and the ones below move along instead of jumping. */
async function fold(node: Element | null | undefined, open: boolean) {
  if (!node || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const shut = { height: "0", minHeight: "0", paddingTop: "0", paddingBottom: "0", opacity: 0, overflow: "hidden" };
  const full = { height: `${node.getBoundingClientRect().height}px`, opacity: 1, overflow: "hidden" };
  dragging = true; // the window isn't drawn again meanwhile
  const folding = node.animate(open ? [shut, full] : [full, shut], { duration: 250, easing: "ease-in-out", fill: open ? "none" : "forwards" });
  // While the window is covered nothing moves: don't wait for it
  await Promise.race([folding.finished.catch(() => {}), new Promise((r) => setTimeout(r, 400))]);
  if (open) folding.cancel(); // if it hasn't moved, it's open anyway
  dragging = false;
}

/** The switch you just pressed. Every change draws the window again, so the new switch picks the
    movement up where the old one was. */
const PRESSED_MS = 350; // as long as "slide-on" in style.css
let pressed: { label: string; on: boolean; at: number } | null = null;

function toggle(checked: boolean, label: string, onChange: (on: boolean) => void) {
  const node = el("label", { class: "switch", title: label },
    el("input", { type: "checkbox", checked, ariaLabel: label, onchange: (e: Event) => {
      const on = (e.target as HTMLInputElement).checked;
      pressed = { label, on, at: performance.now() };
      onChange(on);
    } }),
    el("span"),
    !view.glass && el("i", { ariaHidden: "true" }, checked ? t.on : t.off)); // as Windows does
  // Only if AudioFocus really changed it: after an error the switch just goes back
  if (pressed?.label === label && pressed.on === checked && performance.now() - pressed.at < PRESSED_MS) {
    node.style.setProperty("--since", `${Math.round(pressed.at - performance.now())}ms`);
    node.classList.add(checked ? "turned-on" : "turned-off");
  }
  return node;
}

/** A menu of the system: its button shows the chosen name and two arrows. While the menu is open the
    window isn't drawn again, or the menu would close. It says nothing when it closes without a
    choice, but the pointer is back on the page. */
let menuOpen = false;
let drawLater = false;
for (const event of ["pointermove", "keydown"]) window.addEventListener(event, menuClosed);

function menuClosed() {
  if (!menuOpen) return;
  menuOpen = false;
  if (drawLater) draw();
}

/** While you press a button the window isn't drawn again: the click would land on a button that's gone. It happened
    with a window behind another one, because the same click brings it in front, and then it looks for news. */
let pressing = false;
window.addEventListener("pointerdown", (e) => { pressing = !(e.target instanceof HTMLSelectElement); }, true);
for (const event of ["pointerup", "pointercancel"]) window.addEventListener(event, released, true);
window.addEventListener("blur", released); // of the window only: pressing a button also takes the focus from the one before
window.addEventListener("pointermove", (e) => { if (!e.buttons) released(); }, true);
window.addEventListener("click", () => { pressing = false; }, true); // it arrived: what it asks to draw is drawn at once

function released() {
  if (!pressing) return;
  setTimeout(() => { // the click comes first
    pressing = false;
    if (drawLater) draw();
  });
}

function popUp(label: string, choices: { value: string; name: string }[], chosen: string, onChange: (value: string) => void, waiting = false) {
  const node = el("select", { class: waiting ? "pop-up waiting" : "pop-up", ariaLabel: label,
    onpointerdown: () => { menuOpen = true; },
    onchange: (e: Event) => {
      menuOpen = false;
      onChange((e.target as HTMLSelectElement).value);
    } }, ...choices.map((c) => el("option", { value: c.value }, c.name)));
  node.value = chosen;
  return node;
}

function row(label: string, help: string, control: Node | null, dim = false, icon: Node | null = null) {
  return el("div", { class: dim ? "row dim" : "row" },
    icon,
    el("div", { class: "text" }, el("div", { class: "label" }, label), help && el("div", { class: "help" }, help)),
    control);
}

function optionRow(name: string, label: string, help: string, dim = false) {
  return row(label, help, toggle(view.options[name] as boolean, label, (on) => act("set_option", { name, value: on })), dim);
}

function delayRow(name: string, label: string, help: string, choices: string[], dim: boolean) {
  return row(label, help, popUp(label, choices.map((c) => ({ value: c, name: t.delay[c] ?? c })), String(view.options[name]),
    (value) => act("set_option", { name, value })), dim);
}

function general() {
  const { enabled, resume_media } = view.options;
  const off = !enabled || !resume_media;
  return [
    view.options.two_columns ? el("h2", {}, t.general) : el("p", { class: "about" }, t.generalAbout),
    view.first_start && view.browsers.length === 0 && el("div", { class: "card first" },
      row(t.browsersFirst, t.browsersFirstHelp(view.supported_browsers),
        el("button", { class: "glass", onclick: () => {
          tab = "apps";
          setClosed(t.browsers, false);
          draw();
          root.querySelector("#browsers")!.scrollIntoView();
        } }, t.browsersShow), false, symbol({ id: "sf:puzzlepiece.extension.fill" }))),
    el("div", { class: "card" },
      optionRow("enabled", t.enabled, t.enabledHelp),
      optionRow("resume_media", t.resumeMedia, t.resumeMediaHelp, !enabled),
      view.glass && optionRow("pause_on_ring", t.pauseOnRing, t.pauseOnRingHelp, !enabled), // only macOS tells
      optionRow("open_at_login", t.openAtLogin, t.openAtLoginHelp)),
    el("h2", {}, t.timing),
    el("div", { class: "card" },
      delayRow("resume_after_pause", t.resumeAfterPause, t.resumeAfterPauseHelp, view.resume_choices, off),
      delayRow("after_video_ends", t.afterVideoEnds, t.afterVideoEndsHelp, view.ends_choices, off),
      row(t.forgetAfter, t.forgetAfterHelp, popUp(t.forgetAfter, t.forgetAfterChoices.map(([minutes, name]) => ({ value: String(minutes), name })),
        String(view.options.forget_after), (value) => act("set_option", { name: "forget_after", value: Number(value) })), off)),
    el("h2", {}, t.comingBack),
    el("div", { class: "card" },
      optionRow("fade_in", t.fadeIn, t.fadeInHelp, off),
      optionRow("resume_on_mute", t.resumeOnMute, t.resumeOnMuteHelp, off),
      optionRow("resume_previous_music", t.resumePrevious, t.resumePreviousHelp, off)),
  ];
}

const systemDark = matchMedia("(prefers-color-scheme: dark)");
for (const now of [systemDark, contrast]) now.addEventListener("change", () => { if (view && !dragging) draw(); });

/** The theme on screen: with System, the one macOS asks for. With a contrast theme of Windows the drawings and the
    symbols must stand out on its colors, whatever you chose here. */
function look() {
  if (contrast.matches) return contrastIsDark() ? "dark" : "light";
  const theme = String(view.options.theme);
  return theme === "system" ? (systemDark.matches ? "dark" : "light") : theme;
}

function applyTheme() {
  const html = document.documentElement;
  html.className = look();
  html.style.setProperty("--size", String(points(view.text_size) / normalSize()));
  html.toggleAttribute("data-no-glass", !view.glass);
  const value = view.glass ? view.transparency : 0, [from, to] = view.solid[look()];
  html.style.setProperty("--solid", String(Math.min(1, Math.max(0, (to - value) / (to - from)))));
  html.style.setProperty("--veil", String(1 - Math.max(0, value - to) / (100 - to)));
}

function transparencyRow() {
  const value = view.transparency;
  const shown = el("output", {}, `${value}%`);
  const send = (input: HTMLInputElement, save: boolean) => {
    const now = Math.round(Number(input.value));
    view.transparency = now;
    shown.textContent = `${now}%`;
    input.style.setProperty("--fill", `${now}%`);
    applyTheme();
    invoke("set_transparency", { value: now, save });
  };
  const slider = el("input", {
    type: "range", min: 0, max: 100, step: "1", value: String(value), ariaLabel: t.transparency, class: "volume",
    onpointerdown: () => { dragging = true; },
    onpointerup: () => { dragging = false; },
    onpointercancel: () => { dragging = false; },
    oninput: (e: Event) => send(e.target as HTMLInputElement, false),
    onchange: (e: Event) => { dragging = false; send(e.target as HTMLInputElement, true); },
  });
  slider.style.setProperty("--fill", `${value}%`);
  return row(t.transparency, t.transparencyHelp, el("div", { class: "level" }, slider, shown));
}

/** The words of the rows at 100%: as tall as those of macOS, or of Windows. */
const normalSize = () => (view.glass ? 13 : 14);
/** The size of the words for a text size in percent. */
const points = (percent: number) => Math.round((normalSize() * percent) / 100);
/** As the computer says it: Windows gives its own text size in percent. */
const sizeName = (percent: number) => (view.glass ? `${points(percent)} pt` : `${percent}%`);

function textSizeRow() {
  const sizes = [92, 100, 108, 115]; // 12, 13, 14 and 15 points, the same as in ui.rs
  const last = sizes.length - 1;
  const at = Math.max(0, sizes.indexOf(view.text_size));
  const shown = el("output", {}, sizeName(view.text_size));
  const fill = (step: number) => `${(step / last) * 100}%`;
  // What a row of this window looks like at that size: it changes while you drag
  const sample = el("div", { class: "sample", ariaHidden: "true" },
    el("div", { class: "label" }, t.textSizeSample), el("div", { class: "help" }, t.textSizeSampleHelp));
  // A mark at every step, the longest at the size of the computer: there the window follows it again
  const marks = sizes.map((size, i) => {
    const mark = el("i", { class: size === view.computer_text_size ? "computer" : "" });
    mark.style.setProperty("--at", String(i / last));
    return mark;
  });
  const slider = el("input", {
    type: "range", min: 0, max: last, step: "1", value: String(at), ariaLabel: t.textSize, class: "volume",
    onpointerdown: () => { dragging = true; },
    onpointerup: () => { dragging = false; },
    onpointercancel: () => { dragging = false; },
    // The words change while you drag. The slider stays where it is on screen, also when what is above it grows
    oninput: (e: Event) => {
      const input = e.target as HTMLInputElement;
      const size = sizes[Number(input.value)];
      shown.textContent = sizeName(size);
      input.style.setProperty("--fill", fill(Number(input.value)));
      const before = input.getBoundingClientRect().top;
      document.documentElement.style.setProperty("--size", String(points(size) / normalSize()));
      root.querySelector(".page")!.scrollTop += input.getBoundingClientRect().top - before;
    },
    onchange: (e: Event) => {
      dragging = false;
      act("set_option", { name: "text_size", value: sizes[Number((e.target as HTMLInputElement).value)] });
    },
  });
  slider.style.setProperty("--fill", fill(at));
  return el("div", { class: "text-size" },
    row(t.textSize, t.textSizeHelp, el("div", { class: "level" },
      el("span", { class: "letter small", ariaHidden: "true" }, "A"),
      el("span", { class: "steps" }, slider, ...marks),
      el("span", { class: "letter big", ariaHidden: "true" }, "A"),
      shown)),
    sample);
}

/** A small drawing of this window, with tabs (on Windows a menu on the left) or with two columns. */
function layoutDrawing(columns: boolean) {
  const rect = (kind: string, x: number, y: number, w: number, h: number, r: number) =>
    `<rect class="${kind}" x="${x}" y="${y}" width="${w}" height="${h}" rx="${r}"/>`;
  const box = (x: number, y: number, w: number, h: number, lines: number) =>
    rect("card", x, y, w, h, 3) + Array.from({ length: lines }, (_, i) => rect("line", x + 4, y + 4.5 + i * 7, w * (i % 2 ? 0.45 : 0.62), 2.5, 1.25)).join("");
  // The buttons of the window: on the left on a Mac, on the right on Windows
  const dots = [0, 1, 2].map((i) => `<circle class="line" cx="${view.glass ? 8 + i * 5.5 : 101 + i * 5.5}" cy="${view.glass ? 8 : 7}" r="${view.glass ? 1.8 : 1.4}"/>`).join("");
  const inside = columns
    ? rect("strong", 8, 16, 34, 4.5, 2.25) + box(8, 26, 49, 26, 3) + box(8, 56, 49, 18, 2) + box(63, 26, 49, 17, 2) + box(63, 47, 49, 27, 3)
    : !view.glass
    ? rect("bar", 6, 13, 30, 8, 2) + rect("strong", 10, 15.75, 18, 2.5, 1.25) + [26, 35, 44].map((y) => rect("line", 10, y, 16, 2.5, 1.25)).join("")
      + rect("strong", 42, 15, 26, 4, 2) + box(42, 24, 70, 27, 3) + box(42, 56, 70, 18, 2)
    : rect("bar", 31, 4, 72, 10, 5) + rect("strong", 33, 6, 18, 6, 3) + [54, 71, 88].map((x) => rect("line", x, 7.75, 11, 2.5, 1.25)).join("")
      + box(8, 21, 104, 30, 4) + box(8, 56, 104, 18, 2);
  return el("span", { class: "drawing", ariaHidden: "true", innerHTML:
    `<svg viewBox="0 0 120 80">${rect("window", 0.5, 0.5, 119, 79, view.glass ? 9 : 2)}${dots}${inside}</svg>` });
}

/** Choosing the layout by what it looks like. */
function layoutRow() {
  const choice = (columns: boolean, name: string) => {
    const on = Boolean(view.options.two_columns) === columns;
    return el("button", { class: on ? "layout on" : "layout", ariaLabel: name, ariaPressed: String(on),
      onclick: () => { if (!on) act("set_option", { name: "two_columns", value: columns }); } },
      layoutDrawing(columns), el("span", {}, name));
  };
  return el("div", { class: "row layouts" },
    el("div", { class: "text" }, el("div", { class: "label" }, t.layout), el("div", { class: "help" }, view.glass ? t.layoutHelp : t.layoutHelpWindows)),
    el("div", { class: "choices" }, choice(false, view.glass ? t.layoutTabs : t.layoutMenu), choice(true, t.layoutColumns)));
}

function appearance() {
  return [
    view.options.two_columns && el("h2", {}, t.appearance), // with tabs, it's the name of the tab
    el("div", { class: "card" },
      textSizeRow(), // first: with tabs, nothing above it changes size while you drag
      row(t.theme, t.themeHelp, popUp(t.theme, Object.entries(t.themeName).map(([value, name]) => ({ value, name })), String(view.options.theme),
        (value) => act("set_option", { name: "theme", value }))),
      view.glass && transparencyRow(),
      layoutRow()),
  ];
}

/** Each app's symbol in white, made from its icon, or a symbol of the system ("sf:" and its name).
    "" while it loads or if there isn't one: then the first letter. */
const symbols = new Map<string, string>();

/** For a computer without the symbols of macOS. */
const DRAWN: Record<string, string> = {
  "sf:bell.fill": new URL("./assets/bell.svg", import.meta.url).href,
  "sf:speaker.wave.2.fill": new URL("./assets/speaker.svg", import.meta.url).href,
  "sf:microphone.fill": new URL("./assets/microphone.svg", import.meta.url).href,
  "sf:puzzlepiece.extension.fill": new URL("./assets/extension.svg", import.meta.url).href,
  "sf:plus.circle.fill": new URL("./assets/plus.svg", import.meta.url).href,
  "sf:minus.circle.fill": new URL("./assets/minus.svg", import.meta.url).href,
};

/** Many symbols arrive together: the window is drawn once for all of them. */
let soon = false;
function drawSoon() {
  if (soon) return;
  soon = true;
  setTimeout(() => {
    soon = false;
    if (!dragging) draw();
  }, 50);
}

function symbol(app: { id: string; name?: string }) {
  if (!symbols.has(app.id)) {
    symbols.set(app.id, view.system_mixer ? DRAWN[app.id] ?? "" : "");
    invoke<string | null>("app_symbol", { id: app.id }).then((png) => {
      if (!png) return;
      symbols.set(app.id, `data:image/png;base64,${png}`);
      drawSoon();
    });
  }
  const src = symbols.get(app.id);
  return el("span", { class: "symbol", ariaHidden: "true" }, src ? el("img", { src, alt: "" }) : app.name?.slice(0, 1) ?? "");
}

/** A film app pauses for other sounds and plays again after, like the music apps. */
function roleText(app: App) {
  if (view.refused.includes(app.id)) return (app.film ? t.filmRefused : t.musicRefused)(app.name);
  return t.role[app.only_for_apps ? "filmForCalls" : app.film ? "music" : app.role];
}

function apps() {
  const rows = view.apps.map((app) => {
    if (!editing) {
      const node = row(app.name, roleText(app),
        toggle(app.enabled, app.name, (on) => act("set_app_enabled", { id: app.id, enabled: on })), !app.enabled, symbol(app));
      if (view.refused.includes(app.id)) {
        node.lastElementChild!.before(el("button", { class: "glass", onclick: () => act("open_automation_settings", {}) }, t.openSystemSettings));
      }
      return node;
    }
    const node = row(app.name, roleText(app), null, false, symbol(app));
    node.prepend(el("button", { class: "round", title: `${t.remove} ${app.name}`, ariaLabel: `${t.remove} ${app.name}`,
      onclick: async () => {
        await fold(node, false);
        candidates.set(app.id, { id: app.id, name: app.name, role: app.role, installed: false }); // right below, if you change your mind
        await act("remove_app", { id: app.id });
      } }, symbol({ id: "sf:minus.circle.fill", name: "−" })));
    return node;
  });
  const edit = el("button", { class: editing ? "glass on" : "glass", onclick: () => { editing = !editing; draw(); } }, editing ? t.done : t.edit);
  return [
    el("div", { class: "head" }, el("div", {}, el("h2", {}, t.yourApps), el("p", { class: "about" }, t.appsHelp)), edit),
    el("div", { class: "card your-apps" }, ...rows),
    ...addList(),
  ];
}

/** True if the list looks different. */
function updateCandidates(now: Candidate[]): boolean {
  const before = JSON.stringify([...candidates.values()]);
  // One you uninstalled goes away; one we heard stays
  for (const c of [...candidates.values()]) if (c.installed) candidates.delete(c.id);
  for (const c of now) {
    if (c.installed && candidates.has(c.id)) continue; // heard before: what it played tells more
    // Once seen in a video or a call, it stays an app for those: now it may only be paused
    const role = candidates.get(c.id)?.role === "call" ? "call" : c.role;
    candidates.set(c.id, { ...c, role });
  }
  return JSON.stringify([...candidates.values()]) !== before;
}

function addList() {
  const list = [...candidates.values()].filter((c) => !view.apps.some((a) => a.id === c.id));
  const add = async (c: Candidate) => {
    await act("add_app", { id: c.id, name: c.name, role: c.role });
    const at = view.apps.findIndex((a) => a.id === c.id);
    if (at >= 0) await fold(root.querySelector(".your-apps")?.children[at], true);
  };
  // Only a +: what counts (its videos and calls, or everything) depends on what it plays now
  const card = (apps: Candidate[], kind: string) => apps.length > 0 && el("div", { class: `card ${kind}` }, ...apps.map((c) => {
    const node = row(c.name, "", null, false, symbol(c));
    node.prepend(el("button", { class: "round", title: `${t.add} ${c.name}`, ariaLabel: `${t.add} ${c.name}`, onclick: () => add(c) },
      symbol({ id: "sf:plus.circle.fill", name: "+" })));
    return node;
  }));
  const installed = list.filter((c) => c.installed);
  return [
    el("h2", {}, t.addTitle),
    el("p", { class: "about" }, view.system_mixer ? t.addAppHelpWindows : t.addAppHelp),
    card(list.filter((c) => !c.installed), "heard"),
    installed.length > 0 && el("button", { class: "glass show-installed", ariaExpanded: String(showInstalled), onclick: toggleInstalled },
      showInstalled ? t.hideInstalled : t.showInstalled),
    showInstalled && card(installed, "installed"),
  ];
}

/** The list opens at once with what AudioFocus knows; an app you just installed comes in a moment. */
async function toggleInstalled() {
  if (dragging) return; // still folding
  const list = () => root.querySelector(".card.installed");
  if (showInstalled) await fold(list(), false);
  showInstalled = !showInstalled;
  draw();
  if (!showInstalled) return;
  invoke("audio_apps", { lookAgain: true }); // the answer comes with the next look, every 2 s
  await fold(list(), true);
}

/** The device you just chose. The computer takes a moment to change it (longer with Bluetooth): until then
    your choice shows dimmed. */
const DEVICE_WAIT_MS = 5000;
let picked: { id: Device["id"]; output: boolean; since: number; doneAt: number | null } | null = null;

async function pickDevice(id: Device["id"], output: boolean) {
  const mine = { id, output, since: performance.now(), doneAt: null as number | null };
  picked = mine;
  await act("set_audio_device", { id, output });
  while (picked === mine && !error && mine.doneAt === null && performance.now() - mine.since < DEVICE_WAIT_MS) {
    await new Promise((r) => setTimeout(r, 250));
    const now = await invoke<Device[]>("audio_devices");
    const same = JSON.stringify(now) === JSON.stringify(devices);
    devices = now;
    if (!same && !dragging) draw();
  }
  // Refused, or never changed: show the real device again
  if (picked === mine && mine.doneAt === null) {
    picked = null;
    draw();
  }
}

function deviceRow(output: boolean) {
  const label = output ? t.speakers : t.microphone;
  const usable = devices.filter((d) => (output ? d.output : d.input));
  const current = usable.find((d) => (output ? d.default_output : d.default_input));
  const mine = picked?.output === output ? picked : null;
  if (mine && mine.doneAt === null && current?.id === mine.id) mine.doneAt = performance.now();
  const waiting = mine !== null && mine.doneAt === null;
  const shown = (waiting && usable.find((d) => d.id === mine.id)) || current;
  const choices = usable.map((d) => ({ value: String(d.id), name: d.name }));
  if (!shown) choices.unshift({ value: "", name: t.noDevice });
  return row(label, "", popUp(label, choices, String(shown?.id ?? ""), (id) => { const to = usable.find((d) => String(d.id) === id); if (to) pickDevice(to.id, output); }, waiting), false,
    symbol({ id: output ? "sf:speaker.wave.2.fill" : "sf:microphone.fill" }));
}

function audioDevices() {
  return [el("h2", {}, t.devices), el("div", { class: "card" }, deviceRow(true), deviceRow(false))];
}

/** True if the list looks different. */
function updateMixer(now: MixerApp[]): boolean {
  const before = JSON.stringify([...mixer.values()]);
  if (windowClosed) mixer.clear(); // what plays while you don't see the list isn't in it when you open it
  for (const app of mixer.values()) app.playing = false;
  for (const app of now) {
    // The app keeps volumes less precisely than we do: without this every change would look like two
    const volume = Math.round(app.volume * 1000) / 1000;
    // The same object as before: the slider on screen writes into it
    mixer.set(app.id, Object.assign(mixer.get(app.id) ?? app, { ...app, volume }));
  }
  return JSON.stringify([...mixer.values()]) !== before;
}

/** The last scroll of the window: when, and the slider it moves (null: the page). */
const SAME_SCROLL_MS = 250;
/** As tall as the knob in style.css, or in windows.css. */
const knobPx = () => (view.glass ? 14 : 22);
/** After this long a slider has done two thirds of the way to where you scrolled it. */
const GLIDE_MS = 60;
/** The sound glides by itself between one message and the next (volume_tap.m). */
const TELL_EVERY_MS = 30;
let wheelAt = 0;
let wheelOn: HTMLInputElement | null = null;
let wheelTimer = 0;
let wheelDone = () => {}; // saves the volume the last scroll changed
window.addEventListener("wheel", () => { wheelOn = null; wheelAt = performance.now(); }, { passive: true });

/** The slider you put the pointer on yourself (its app), not one that came under it because the page
    scrolled. The browser says "pointermove" for both, but in the second the pointer is where it was. */
let pointedAt: string | undefined;
let pointer = { x: -1, y: -1 };
window.addEventListener("pointermove", (e) => {
  if (e.clientX === pointer.x && e.clientY === pointer.y) return;
  pointer = { x: e.clientX, y: e.clientY };
  pointedAt = (e.target as HTMLElement).dataset?.app;
});
const onKnob = (slider: HTMLElement, e: WheelEvent) => {
  const { top, height } = slider.getBoundingClientRect();
  return Math.abs(e.clientY - (top + height / 2)) <= knobPx() / 2;
};

/** Always in the list, above the apps. */
const SYSTEM_SOUNDS = "system-sounds";

function volumes() {
  const isSystem = (app: MixerApp) => app.id === SYSTEM_SOUNDS;
  const apps = [...mixer.values()].sort((a, b) =>
    Number(isSystem(b)) - Number(isSystem(a)) || a.name.localeCompare(b.name));
  const rows = apps.map((app) => {
    const percent = Math.round(app.volume * 1000) / 10;
    const shown = el("output", {}, `${Math.round(percent)}%`);
    const show = (input: HTMLInputElement) => {
      shown.textContent = `${Math.round(Number(input.value))}%`;
      input.style.setProperty("--fill", `${input.value}%`);
    };
    const send = (input: HTMLInputElement, save: boolean) => {
      app.volume = Math.round(Number(input.value) * 10) / 1000;
      show(input);
      invoke("set_app_volume", { id: app.id, name: app.name, volume: app.volume, save });
    };
    // Two fingers or the wheel on the slider: away from you or to the right is louder
    let level = percent; // where it is going: the slider and the sound glide there
    let gliding = false;
    const glide = (input: HTMLInputElement) => {
      let last = performance.now(), told = 0;
      const step = () => {
        if (!gliding) return;
        const now = performance.now();
        const left = level - Number(input.value);
        gliding = Math.abs(left) > 0.05; // a fraction of a pixel
        input.value = String(gliding ? Number(input.value) + left * (1 - Math.exp((last - now) / GLIDE_MS)) : level);
        last = now;
        show(input);
        if (now - told > TELL_EVERY_MS || !gliding) {
          told = now;
          send(input, false);
        }
        requestAnimationFrame(step);
      };
      gliding = true;
      requestAnimationFrame(step);
    };
    const wheel = (e: Event) => {
      const w = e as WheelEvent & { webkitDirectionInvertedFromDevice?: boolean };
      const input = w.target as HTMLInputElement;
      const goingOn = performance.now() - wheelAt < SAME_SCROLL_MS;
      // Not ours: the page scrolls
      if (w.ctrlKey || (goingOn ? wheelOn !== input : pointedAt !== app.id || !onKnob(input, w))) return;
      w.preventDefault();
      w.stopPropagation();
      if (wheelOn !== input) wheelDone(); // from one slider straight to another
      if (!goingOn) {
        level = Number(input.value);
        invoke("trackpad_on_slider");
      }
      wheelOn = input;
      wheelAt = performance.now();
      const natural = w.webkitDirectionInvertedFromDevice ? -1 : 1;
      const louder = natural * (Math.abs(w.deltaX) > Math.abs(w.deltaY) ? w.deltaX : -w.deltaY);
      // As far as your fingers on a trackpad; a click of the wheel is longer than that: 5%
      const step = (louder / input.clientWidth) * 100;
      level = Math.max(0, Math.min(100, level + Math.max(-5, Math.min(5, step))));
      dragging = true;
      if (!gliding) glide(input);
      wheelDone = () => {
        clearTimeout(wheelTimer);
        wheelDone = () => {};
        gliding = dragging = false;
        input.value = String(level);
        send(input, true);
      };
      clearTimeout(wheelTimer);
      wheelTimer = setTimeout(() => wheelDone(), 400);
    };
    const slider = el("input", {
      type: "range", min: 0, max: 100, step: "any", value: String(percent), ariaLabel: app.name, class: "volume", "data-app": app.id,
      onpointerdown: () => { wheelDone(); dragging = true; },
      onpointerup: () => { dragging = false; }, // a click that didn't move fires no "change"
      onpointercancel: () => { dragging = false; },
      onwheel: wheel,
      oninput: (e: Event) => send(e.target as HTMLInputElement, false),
      onchange: (e: Event) => { dragging = false; send(e.target as HTMLInputElement, true); },
    });
    slider.style.setProperty("--fill", `${percent}%`);
    const help = app.error ?? (isSystem(app) ? t.systemSoundsHelp : app.playing ? "" : t.notPlaying);
    return row(app.name, help, el("div", { class: "level" }, slider, shown), false,
      symbol(isSystem(app) ? { id: "sf:bell.fill" } : app));
  });
  if (!apps.some((app) => !isSystem(app))) rows.push(el("div", { class: "row help" }, t.noPlaying));
  return [el("h2", {}, t.volume), el("p", { class: "about" }, view.system_mixer ? t.volumeHelpWindows : t.volumeHelp), el("div", { class: "card" }, ...rows),
    view.purple_dot && el("p", { class: "about" }, t.purpleDot)];
}

/** White, like the symbols of your apps. They come with AudioFocus: a browser you don't have has no
    icon to make one from. */
const BROWSER_LOGOS: Record<string, string> = {
  "Firefox": new URL("./assets/browsers/firefox.png", import.meta.url).href,
  "Google Chrome": new URL("./assets/browsers/chrome.svg", import.meta.url).href,
  "Microsoft Edge": new URL("./assets/browsers/edge.svg", import.meta.url).href,
  "Arc": new URL("./assets/browsers/arc.svg", import.meta.url).href,
};

function browsers() {
  const logo = (name: string, installed = true) => {
    const src = BROWSER_LOGOS[name];
    if (!src) return symbol({ id: "sf:puzzlepiece.extension.fill" });
    return el("span", { class: installed ? "symbol" : "symbol missing", ariaHidden: "true" }, el("img", { src, alt: "" }));
  };
  const getExtension = (name: string, store: string) =>
    el("button", { class: "glass", title: t.getExtensionTitle(store), onclick: () => act("get_extension", { name }) }, t.getExtension);
  const rows = [
    ...view.browsers.map((b) => row(b.name, t.extensionConnected(b.version), null, false, logo(b.name))),
    ...view.other_browsers.map(([name, installed, version, store]) =>
      row(name, !installed ? t.notInstalled : version === null ? t.notConnected : t.extensionClosed(version),
        store && (!installed || version === null) ? getExtension(name, store) : null, false, logo(name, installed))),
  ];
  return [el("h2", { id: "browsers" }, t.browsers), el("p", { class: "about" }, t.browsersHelp(view.supported_browsers.length)), el("div", { class: "card" }, ...rows)];
}

/** The sections you closed, with two columns. By their title; kept for the next time. */
const closed = new Set<string>(JSON.parse(localStorage.getItem("closed-sections") ?? "[]"));

/** "Add an app" opens by itself when there is an app you played, and is closed when there is none. What you
    do with it counts until that changes. */
let addSection: { found: boolean; shut: boolean } | null = null;

function isClosed(title: string, body: Element) {
  if (title !== t.addTitle) return closed.has(title);
  const found = body.querySelector(".card.heard") !== null; // the list is only there with apps in it
  if (addSection?.found !== found) addSection = { found, shut: !found };
  return addSection.shut;
}

function setClosed(title: string, shut: boolean) {
  if (title === t.addTitle) {
    if (addSection) addSection.shut = shut;
    return;
  }
  if (shut) closed.add(title);
  else closed.delete(title);
  localStorage.setItem("closed-sections", JSON.stringify([...closed]));
}

/** Each title of a column opens and closes what is under it, up to the next title. */
function collapsible(column: Element) {
  const isTitle = (node: Element) => node.matches("h2, .head");
  for (const top of [...column.children].filter(isTitle)) {
    const title = top.matches("h2") ? (top as HTMLElement) : top.querySelector("h2")!;
    const name = title.textContent ?? "";
    const body = el("div", { class: "section", "data-section": name });
    while (top.nextElementSibling && !isTitle(top.nextElementSibling)) body.append(top.nextElementSibling);
    top.after(body);
    const shut = isClosed(name, body);
    body.hidden = shut;
    top.classList.toggle("shut", shut);
    title.classList.add("fold");
    title.setAttribute("role", "button");
    title.setAttribute("aria-expanded", String(!shut));
    title.tabIndex = 0;
    const toggle = async () => {
      if (dragging) return; // still folding
      if (body.hidden) {
        setClosed(name, false);
        draw();
        await fold([...root.querySelectorAll<HTMLElement>(".section")].find((s) => s.dataset.section === name), true);
      } else {
        await fold(body, false);
        setClosed(name, true);
        draw();
      }
    };
    title.addEventListener("click", toggle);
    title.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      toggle();
    });
  }
}

function help() {
  return [el("h2", {}, t.help), el("div", { class: "card" },
    row(t.feedbackRow, t.feedbackRowHelp, el("button", { class: "glass", onclick: openFeedback }, t.feedback)))];
}

/** The last line of the page: click it to read the code. */
function openSource() {
  return el("button", { class: "open-source", role: "link", title: t.openSourceTitle, onclick: () => invoke("open_code_page") }, t.openSource);
}

/** Outside #app, so it stays open when the window is drawn again. Closed before it's sent, it keeps what you wrote. */
let feedback: HTMLDialogElement | null = null;

function openFeedback() {
  if (!feedback) document.body.append(feedback = newFeedback());
  if (!feedback.open) feedback.showModal();
}

function closeFeedback() {
  feedback?.close();
}

function newFeedback() {
  let sent = false;
  // Only Close and Send look like buttons: the others are links, next to what they explain
  const link = (text: string, onclick: () => void, title = "") => el("button", { class: "link", type: "button", role: "link", title, onclick }, text);
  const close = () => el("button", { class: "glass", type: "button", onclick: closeFeedback }, t.close);
  // As long as the website lets them be: functions/feedback.js
  const message = el("textarea", { class: "field", rows: 5, maxLength: 5000, placeholder: t.feedbackExample, ariaLabel: t.feedbackMessage, autofocus: true });
  const email = el("input", { class: "field", type: "email", maxLength: 254, placeholder: t.feedbackEmailExample, autocomplete: "email" });
  const failed = el("p", { class: "error", role: "alert" });
  const send = el("button", { class: "glass on", type: "submit" }, t.send);

  const waiting = (on: boolean) => {
    for (const control of [message, email, send]) control.disabled = on;
    send.textContent = on ? t.sending : t.send;
  };
  const submit = async (e: Event) => {
    e.preventDefault();
    failed.textContent = "";
    if (!/^([^\s@]+@[^\s@]+\.[^\s@]+)?$/.test(email.value)) {
      failed.textContent = t.feedbackFailed.email;
      email.focus();
      return;
    }
    waiting(true);
    try {
      await invoke("send_feedback", { message: message.value, email: email.value });
    } catch (why) {
      waiting(false);
      failed.textContent = t.feedbackFailed[why as keyof typeof t.feedbackFailed] ?? t.feedbackFailed.failed;
      send.focus();
      return;
    }
    sent = true;
    if (!dialog.open) return forget();
    const done = close();
    dialog.replaceChildren(el("h2", {}, t.feedback), el("p", { role: "status" }, t.feedbackSent), el("div", { class: "end" }, done));
    done.focus();
  };
  /** The next one starts empty. */
  const forget = () => {
    dialog.remove();
    feedback = null;
  };
  const dialog = el("dialog", { class: "feedback", ariaLabel: t.feedback, onclose: () => { if (sent) forget(); } },
    el("h2", {}, t.feedback),
    el("form", { noValidate: true, onsubmit: submit },
      el("p", { class: "help" }, t.feedbackAbout),
      message,
      el("label", {}, t.feedbackEmail, email),
      el("p", { class: "help" }, t.logAbout),
      el("p", { class: "help links" }, link(t.showLog, () => invoke("show_log")), link(t.privacy, () => invoke("open_privacy_page"), t.privacyTitle)),
      failed,
      el("div", { class: "end" }, close(), send)));
  return dialog;
}

function updateButton(update: Update) {
  return el("button", { class: "glass update", disabled: update.updating, title: update.updating ? "" : t.updateTitle(update.version, view.version),
    onclick: () => act("start_update", {}) },
    el("i", { class: "new-dot" }), el("span", {}, update.updating ? t.updating(update.percent) : t.update));
}

let failedBefore: Update["failed"] = null;

/** Why it didn't update, and the page to do it by hand. */
function updateFailed() {
  if (!view.update?.failed) return null;
  const why = view.update.failed === "install" && view.glass ? "installMac" : view.update.failed;
  return el("div", { class: "update-failed", role: "alert" },
    el("p", {}, t.updateFailed[why](view.update.version, view.version)),
    el("button", { class: "glass", onclick: () => invoke("open_download_page") }, t.downloadPage));
}

const TABS = [
  { id: "general", name: t.general, content: () => [...general(), ...help(), openSource()] },
  { id: "apps", name: t.apps, content: () => [...apps(), ...browsers()] },
  { id: "sound", name: t.sound, content: () => [...volumes(), ...audioDevices()] },
  { id: "appearance", name: t.appearance, content: appearance },
];

function draw() {
  if (!view) return;
  if (menuOpen || pressing) {
    drawLater = true;
    return;
  }
  drawLater = false;
  const before = root.querySelector<HTMLElement>(".page");
  const columns = view.options.two_columns as boolean;
  const shown = columns ? "all" : tab;
  const scroll = before?.dataset.tab === shown ? before.scrollTop : 0;
  // On a Mac the title bar is hidden: these move the window
  const drag: Record<string, string> = view.glass ? { "data-tauri-drag-region": "" } : {};
  const only = (nodes: unknown[]) => nodes.filter((node) => node instanceof Node);
  root.className = columns ? "two-columns" : "";
  applyTheme();
  root.replaceChildren(
    el("header", drag,
      el("h1", drag, t.title),
      columns ? el("p", drag, t.subtitle) : el("nav", { class: "tabs" }, ...TABS.map(({ id, name }) =>
        el("button", { class: id === tab ? "on" : "", "data-tab": id, title: view.glass ? "" : name, ariaCurrent: id === tab ? "page" : "false",
          onclick: () => { tab = id; editing = false; draw(); } }, name))),
      view.update
        ? updateButton(view.update)
        : el("p", { class: "version", ...drag }, `${t.version} ${view.version}`)),
    ...only([!view.glass && !columns && el("h1", { class: "page-title" }, TABS.find(({ id }) => id === tab)!.name)]),
    el("main", { class: "page", "data-tab": shown },
      error ? el("p", { class: "error" }, error) : "",
      updateFailed() ?? "",
      ...(columns
        ? [el("div", { class: "columns" },
            el("div", {}, ...only([...general(), ...browsers(), ...appearance()])),
            el("div", {}, ...only([...apps(), ...volumes(), ...audioDevices(), ...help()]))),
          openSource()] // not in Help, which can be closed
        : only(TABS.find(({ id }) => id === tab)!.content()))));
  if (columns) root.querySelectorAll(".columns > div").forEach(collapsible);
  const failed = view.update?.failed ?? null;
  root.querySelector(".page")!.scrollTop = failed && failed !== failedBefore ? 0 : scroll; // the message is at the top
  failedBefore = failed;
}

async function refresh() {
  let now: MixerApp[], toAdd: Candidate[];
  [view, devices, now, toAdd] = await Promise.all([
    invoke<View>("get_view"), invoke<Device[]>("audio_devices"), invoke<MixerApp[]>("mixer_apps"), invoke<Candidate[]>("audio_apps"),
  ]);
  updateMixer(now);
  updateCandidates(toAdd);
  draw();
}

// Headphones plugged in, an app starts playing: look again while the window is open
setInterval(async () => {
  if (windowClosed || document.hidden || dragging) return;
  const [nowDevices, nowMixer, toAdd] = await Promise.all([
    invoke<Device[]>("audio_devices"), invoke<MixerApp[]>("mixer_apps"), invoke<Candidate[]>("audio_apps"),
  ]);
  const devicesChanged = JSON.stringify(nowDevices) !== JSON.stringify(devices);
  devices = nowDevices;
  const mixerChanged = updateMixer(nowMixer);
  const toAddChanged = updateCandidates(toAdd);
  if ((mixerChanged || toAddChanged || devicesChanged) && !dragging) draw();
}, 2000);

listen("changed", refresh);
// While it downloads only the button changes
listen<Update | null>("update", ({ payload }) => {
  if (!view || !payload) return;
  view.update = payload;
  root.querySelector(".update")?.replaceWith(updateButton(payload));
});
listen("closed", () => {
  closeFeedback();
  windowClosed = true;
  mixer.clear(); // next time only what plays then, and the volumes you lowered
  showInstalled = false;
  draw();
});
function opened() {
  if (!windowClosed) return;
  mixer.clear();
  windowClosed = false;
  refresh();
}
// It may have been shown before this page was listening
listen("opened", opened).then(async () => { if (await invoke<boolean>("window_open")) opened(); });
window.addEventListener("focus", refresh); // "Open at login" can change in System Settings
refresh();
