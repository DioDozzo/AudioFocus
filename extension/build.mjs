// Makes the three packages from the same files; each one gets a manifest without the other browsers' parts.
// Run from anywhere: node extension/build.mjs
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { basename, dirname, join } from "node:path";

const here = import.meta.dirname;
const dist = join(here, "dist");
const files = ["background.js", "content.js", "page-hook.js", "popup.html", "popup.js", "fonts"];

// The icons a manifest uses: only these go in the package, so each browser gets its own and no old icon slips in
function iconsOf(manifest) {
  const action = manifest.action ?? {};
  return new Set([
    ...Object.values(manifest.icons ?? {}),
    ...Object.values(action.default_icon ?? {}),
    ...(action.theme_icons ?? []).flatMap((icon) => [icon.light, icon.dark]),
  ]);
}

function build(folder, changeManifest) {
  const out = join(dist, folder);
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  for (const file of files) {
    cpSync(join(here, file), join(out, file), {
      recursive: true,
      filter: (path) => basename(path) !== ".DS_Store",
    });
  }
  cpSync(join(here, "../LICENSE"), join(out, "LICENSE.txt"));
  const manifest = JSON.parse(readFileSync(join(here, "manifest.json"), "utf8"));
  changeManifest(manifest);
  for (const icon of iconsOf(manifest)) {
    mkdirSync(dirname(join(out, icon)), { recursive: true });
    cpSync(join(here, icon), join(out, icon));
  }
  writeFileSync(join(out, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");
  return { out, version: manifest.version };
}

function zip(name, cwd, what) {
  const path = join(dist, name);
  rmSync(path, { force: true });
  execFileSync("zip", ["-qr", path, what], { cwd });
  console.log(path);
}

function forChromium(manifest) {
  delete manifest.browser_specific_settings;
  delete manifest.background.scripts;
  delete manifest.action.theme_icons; // only Firefox changes the button's colour with the bar: Chrome, Arc and Edge keep the grey one
  manifest.minimum_chrome_version = "111"; // first version with content scripts in the MAIN world
}

// Arc/Chrome: the zip holds a folder, to extract and "Load unpacked"
const chromium = build("AudioFocus-extension", forChromium);
zip(`audiofocus-arc-chrome-${chromium.version}.zip`, dist, basename(chromium.out));

// Chrome Web Store and Edge Add-ons, the same zip: they want manifest.json at the top. Without "key", which is only for
// "Load unpacked": each store gives its own id, to add to CHROMIUM_EXTENSIONS in native_host.rs
const store = build("chrome-web-store", (manifest) => {
  forChromium(manifest);
  delete manifest.key;
});
zip(`audiofocus-chrome-web-store-${store.version}.zip`, store.out, ".");

// Firefox: Mozilla wants manifest.json at the top of the zip
const firefox = build("firefox", (manifest) => {
  delete manifest.key;
  delete manifest.background.service_worker;
});
zip(`audiofocus-firefox-${firefox.version}.zip`, firefox.out, ".");
// Local Firefox: same current source, but with the development ID used by the local app.
const firefoxLocal = build("firefox_local", (manifest) => {
  delete manifest.key;
  delete manifest.background.service_worker;
  manifest.browser_specific_settings.gecko.id = "audiofocus@local.dev";
});
zip("firefox_local.zip", firefoxLocal.out, ".");
