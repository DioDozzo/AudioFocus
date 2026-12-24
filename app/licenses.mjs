// Makes src-tauri/licenses/third-party.txt: the licenses of everything AudioFocus is made of, for Mac and Windows.
// It goes with the app. Part of `npm run build`, so it's always about the components of this build.
// It stops if a component has a license that doesn't go with the GPL-3.0, or no text of its license.
import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const here = import.meta.dirname;
const out = join(here, "src-tauri/licenses/third-party.txt");
const PLATFORMS = ["aarch64-apple-darwin", "x86_64-pc-windows-gnu", "x86_64-pc-windows-msvc"];

/** Licenses that may be part of a GPL-3.0 program: https://www.gnu.org/licenses/license-list.html */
const COMPATIBLE = new Set([
  "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "CC0-1.0", "ISC", "MIT", "MIT-0", "MPL-2.0",
  "Unicode-3.0", "Unlicense", "Zlib",
]);

/** Components that come without the text of their license, by the start of their name: the text is in license-texts/ */
const TEXTS = [
  [/^(block2|dispatch2|objc2)(-|$)/, "objc2.txt"],
  [/^webview2-com(-|$)/, "webview2-com.txt"],
  [/^alloc-stdlib$/, "alloc-stdlib.txt"],
  [/^selectors$/, "mpl-2.0.txt"],
];

/** Parts of the app that aren't in the lists of Cargo and npm */
const OTHERS = [
  { name: "Rust standard library", version: "", license: "MIT OR Apache-2.0", page: "https://github.com/rust-lang/rust", texts: [ours("rust-std.txt")] },
  { name: "Microsoft WebView2 Loader", version: "(Windows)", license: "BSD-3-Clause", page: "https://www.nuget.org/packages/Microsoft.Web.WebView2", texts: [ours("webview2-loader.txt")] },
];

function ours(file) {
  return readFileSync(join(here, "license-texts", file), "utf8");
}

/** "MIT OR (Apache-2.0 AND ISC)": true if there is a choice that goes with the GPL-3.0. */
export function isCompatible(license) {
  const words = (license ?? "").replaceAll("/", " OR ").match(/[()]|[^\s()]+/g) ?? [];
  let at = 0;
  const either = () => {
    let ok = both();
    while (words[at] === "OR") { at++; ok = both() || ok; }
    return ok;
  };
  const both = () => {
    let ok = one();
    while (words[at] === "AND") { at++; ok = one() && ok; }
    return ok;
  };
  const one = () => {
    if (words[at] === "(") {
      at++;
      const ok = either();
      return words[at++] === ")" && ok;
    }
    const ok = COMPATIBLE.has(words[at++]);
    if (words[at] === "WITH") at += 2; // an exception only allows more
    return ok;
  };
  return either() && at === words.length;
}

/** The files with a license or a notice in the folder of a component. */
function textsIn(folder) {
  const files = readdirSync(folder).filter((name) => /^(licen[cs]e|copying|copyright|notice|unlicense)/i.test(name)).sort();
  return files.flatMap((name) => {
    const path = join(folder, name);
    return statSync(path).isDirectory() ? readdirSync(path).sort().map((file) => join(path, file)) : [path];
  }).map((path) => readFileSync(path, "utf8"));
}

function rust() {
  const args = ["metadata", "--format-version", "1", "--locked", ...PLATFORMS.flatMap((platform) => ["--filter-platform", platform])];
  const cargo = JSON.parse(execFileSync("cargo", args, { cwd: join(here, "src-tauri"), maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] }));
  const nodes = new Map(cargo.resolve.nodes.map((node) => [node.id, node]));
  // Only what ends up in the app: not what builds it (kind "build") or tests it ("dev")
  const used = new Set([cargo.resolve.root]);
  for (const id of used) {
    for (const dep of nodes.get(id).deps) if (dep.dep_kinds.some(({ kind }) => kind === null)) used.add(dep.pkg);
  }
  used.delete(cargo.resolve.root);
  return cargo.packages.filter(({ id }) => used.has(id)).map((p) => ({
    name: p.name, version: p.version, license: p.license, page: p.repository ?? `https://crates.io/crates/${p.name}`, texts: textsIn(dirname(p.manifest_path)),
  }));
}

function javascript() {
  const lock = JSON.parse(readFileSync(join(here, "package-lock.json"), "utf8"));
  return Object.entries(lock.packages).filter(([path, p]) => path && !p.dev).map(([path, p]) => {
    const name = path.replace(/^.*node_modules\//, "");
    return { name, version: p.version, license: p.license, page: `https://www.npmjs.com/package/${name}`, texts: textsIn(join(here, path)) };
  });
}

function make() {
  const components = [...rust(), ...javascript(), ...OTHERS];
  const wrong = [];
  for (const c of components) {
    if (!isCompatible(c.license)) wrong.push(`${c.name} ${c.version}: is its license, ${c.license}, compatible with the GPL-3.0?`);
    const kept = TEXTS.find(([name]) => name.test(c.name));
    if (!c.texts.length && kept) c.texts = [ours(kept[1])];
    if (!c.texts.length) wrong.push(`${c.name} ${c.version}: no text of its license (${c.license}). Put it in license-texts/, and its name in licenses.mjs`);
  }
  if (wrong.length) throw new Error(`the licenses of the components\n${wrong.join("\n")}`);

  // The same text is there once, after the names of all the components that use it
  const byText = new Map();
  for (const c of components) {
    for (const text of c.texts) {
      const key = text.replace(/\s+/g, " ").trim();
      if (!byText.has(key)) byText.set(key, { text: text.replaceAll("\r\n", "\n").trim(), names: new Set() });
      byText.get(key).names.add(`${c.name} ${c.version}`.trim());
    }
  }
  const line = "=".repeat(100);
  const list = components.map((c) => `${`${c.name} ${c.version}`.trim()}: ${c.license}, ${c.page}`).sort((a, b) => a.localeCompare(b, "en"));
  const texts = [...byText.values()].map(({ text, names }) => `${line}\n${[...names].join(", ")}\n${line}\n\n${text}\n`);
  writeFileSync(out, `AudioFocus is made with these components. Thank you to the people who wrote them.\n\n${list.join("\n")}\n\n\n${texts.join("\n\n")}`);
  return components.length;
}

if (process.argv[1] === import.meta.filename) {
  try {
    console.log(`${out}: ${make()} components`);
  } catch (e) {
    console.error(`Stopped: ${e.message}`);
    process.exit(1);
  }
}
