// The small window that a click on the AudioFocus icon opens on Windows: the same as the menu of macOS.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { t } from "./strings";
import type { Update } from "./update";

interface App { id: string; name: string; volume: number; playing: boolean }
interface PanelView { enabled: boolean; resume_media: boolean; update: Update | null; light: boolean; round: boolean; apps: App[] }

const SYSTEM_SOUNDS = "system-sounds";
const BELL = new URL("./assets/bell.svg", import.meta.url).href;
/** The same as in volumes.css. */
const WIDTH = 300;
/** One click of the wheel. */
const NOTCH = 5;

const main = document.querySelector("main")!;

function make<K extends keyof HTMLElementTagNameMap>(tag: K, className = "", text = ""): HTMLElementTagNameMap[K] {
  const made = document.createElement(tag);
  made.className = className;
  made.textContent = text;
  return made;
}

function line(text: string, clicked: () => void, className = "") {
  const button = make("button", `line ${className}`, text);
  button.addEventListener("click", clicked);
  return button;
}

/** A line with a check mark. */
function option(text: string, name: string) {
  const button = line(text, async () => {
    await invoke("set_option", { name, value: button.ariaChecked !== "true" });
    refresh();
  });
  button.role = "menuitemcheckbox";
  return button;
}

const enabled = option(t.enabled, "enabled");
const resumeMedia = option(t.resumeMedia, "resume_media");
const list = make("div", "apps");
const update = line(t.update, () => invoke("panel_close", { then: "update" }), "update");
main.append(enabled, resumeMedia, make("hr"), make("h1", "", t.volume), list, make("hr"), update,
  line(t.settings, () => invoke("panel_close", { then: "settings" })),
  line(t.quit, () => invoke("panel_close", { then: "quit" })));

// --- The volumes ---

interface Row { element: HTMLElement; show: (volume: number) => void; busy: () => boolean }
const rows = new Map<string, Row>();
/** Those on screen. An app that stops playing stays until you close the window: nothing moves away
    from under the pointer. */
const seen = new Set<string>([SYSTEM_SOUNDS]);

function row(app: App): Row {
  const name = app.id === SYSTEM_SOUNDS ? t.system : app.name;
  const element = make("div", "app");
  const symbol = make("span", "symbol", app.id === SYSTEM_SOUNDS ? "" : name.slice(0, 1).toUpperCase());
  const draw = (url: string) => {
    symbol.textContent = "";
    symbol.style.setProperty("--symbol", `url("${url}")`);
    symbol.classList.add("drawn");
  };
  if (app.id === SYSTEM_SOUNDS) draw(BELL);
  else invoke<string | null>("app_symbol", { id: app.id }).then((png) => { if (png) draw(`data:image/png;base64,${png}`); });
  const label = make("span", "name", name);
  label.title = name;
  const slider = make("input");
  Object.assign(slider, { type: "range", min: "0", max: "100", step: "any", ariaLabel: name });
  const percent = make("output");
  element.append(symbol, label, slider, percent);

  let dragging = false;
  let target = 0; // where the wheel is taking it: the slider and the sound glide there
  let frame = 0;
  let timer = 0;
  const show = (value: number) => {
    slider.value = String(value);
    slider.style.setProperty("--fill", `${value}%`);
    percent.textContent = `${Math.round(value)}%`;
  };
  const send = (value: number, save: boolean) => {
    show(value);
    invoke("set_app_volume", { id: app.id, name: app.name, volume: Math.round(value * 10) / 1000, save });
  };
  const stop = () => {
    cancelAnimationFrame(frame);
    clearTimeout(timer);
    frame = timer = 0;
  };
  // While you drag, the sound changes at once; it is saved when you let go
  slider.addEventListener("pointerdown", () => { stop(); dragging = true; });
  for (const end of ["pointerup", "pointercancel"]) slider.addEventListener(end, () => { dragging = false; });
  slider.addEventListener("input", () => { stop(); send(Number(slider.value), false); });
  slider.addEventListener("change", () => { dragging = false; send(Number(slider.value), true); });
  // The wheel or two fingers anywhere on the row: away from you or to the right is louder
  element.addEventListener("wheel", (e) => {
    const scrolls = list.scrollHeight > list.clientHeight;
    if (dragging || e.ctrlKey || (scrolls && e.target !== slider)) return;
    e.preventDefault();
    const louder = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : -e.deltaY;
    if (!timer) target = Number(slider.value);
    target = Math.max(0, Math.min(100, target + Math.max(-NOTCH, Math.min(NOTCH, louder / 2))));
    const glide = () => {
      const left = target - Number(slider.value);
      const there = Math.abs(left) < 0.2;
      send(there ? target : Number(slider.value) + left * 0.25, false);
      frame = there ? 0 : requestAnimationFrame(glide);
    };
    if (!frame) frame = requestAnimationFrame(glide);
    clearTimeout(timer);
    timer = window.setTimeout(() => { stop(); send(target, true); }, 400);
  }, { passive: false });
  return { element, show, busy: () => dragging || timer !== 0 };
}

function showUpdate(now: Update | null) {
  update.hidden = !now;
  if (!now) return;
  update.textContent = now.updating ? t.updating(now.percent) : t.updateLine(now.version);
  update.disabled = now.updating;
}

let open = false;
let asked = 0;

async function refresh() {
  const mine = ++asked;
  const view = await invoke<PanelView>("panel_view");
  if (mine !== asked) return; // a newer one is coming
  document.documentElement.classList.toggle("light", view.light);
  document.documentElement.classList.toggle("round", view.round);
  enabled.ariaChecked = String(view.enabled);
  resumeMedia.ariaChecked = String(view.resume_media);
  resumeMedia.disabled = !view.enabled; // with AudioFocus off it does nothing
  showUpdate(view.update);
  for (const app of view.apps) {
    if (app.playing) seen.add(app.id);
    if (!seen.has(app.id)) continue;
    if (!rows.has(app.id)) rows.set(app.id, row(app));
    const { show, busy } = rows.get(app.id)!;
    if (!busy()) show(Math.round(app.volume * 1000) / 10);
  }
  // In the order of the list: the system's own sounds first, then by name
  const shown = view.apps.filter((app) => seen.has(app.id)).map((app) => rows.get(app.id)!.element);
  if (shown.length !== list.children.length || shown.some((element, i) => element !== list.children[i])) list.replaceChildren(...shown);
  fit();
}

let told = "";
/** The window is as tall as what is in it. */
function fit(always = false) {
  const height = main.offsetHeight - list.clientHeight + list.scrollHeight;
  const size = { width: WIDTH * devicePixelRatio, height: height * devicePixelRatio };
  if (!always && JSON.stringify(size) === told) return;
  told = JSON.stringify(size);
  invoke("panel_fit", size);
}

listen("panel-open", async () => {
  open = true;
  seen.clear();
  seen.add(SYSTEM_SOUNDS);
  (document.activeElement as HTMLElement | null)?.blur();
  await refresh();
  fit(true); // the answer AudioFocus waits for to show the window
});
listen("panel-closed", () => { open = false; });
listen("changed", refresh);
listen<Update | null>("update", (event) => showUpdate(event.payload));
setInterval(() => { if (open) refresh(); }, 1000);
window.addEventListener("resize", () => fit()); // on a screen with another scale
window.addEventListener("keydown", (e) => { if (e.key === "Escape") invoke("panel_close"); });
window.addEventListener("contextmenu", (e) => e.preventDefault());
refresh();
