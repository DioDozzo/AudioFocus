// npm run release: a new version of AudioFocus, from the number to the page where you download it.
// GitHub builds it (.github/workflows/release.yml) as a draft that only we see. It becomes public only
// after a yes to the last question. Stopped halfway? Run it again: it goes on from the draft.
import { execFile, execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";

const here = import.meta.dirname;
const root = join(here, "..");
const WORKFLOW = "release.yml";
/** What a release must have. The website links to some of these names */
export const ASSETS = [
  "AudioFocus-mac-apple-silicon.zip", "AudioFocus-mac-apple-silicon.app.tar.gz", "AudioFocus-mac-apple-silicon.app.tar.gz.sig",
  "AudioFocus-windows-setup.exe", "AudioFocus-windows-setup.exe.sig", "latest.json",
];
/** GitHub doesn't take longer notes than 125000 characters */
const NOTES_UP_TO = 120_000;

// ---- The number of the version

const JSON_VERSION = /^( {2}"version": ")([^"]*)/m;
/** Where the number is written. Without Cargo.lock the build stops: licenses.mjs uses `cargo metadata --locked` */
const PLACES = {
  "app/package.json": JSON_VERSION,
  "app/package-lock.json": /("name": "AudioFocus",\n +"version": ")([^"]*)/g,
  "app/src-tauri/Cargo.toml": /^(version = ")([^"]*)/m,
  "app/src-tauri/Cargo.lock": /^(name = "app"\nversion = ")([^"]*)/m,
  "app/src-tauri/tauri.conf.json": JSON_VERSION,
  "extension/manifest.json": JSON_VERSION,
};
export const VERSION_FILES = Object.keys(PLACES);

export function versionIn(file, text) {
  const found = [...text.matchAll(new RegExp(PLACES[file], PLACES[file].flags.replace("g", "") + "g"))].map((match) => match[2]);
  const all = new Set(PLACES[file].global ? found : found.slice(0, 1));
  if (all.size !== 1) throw new Error(`${file}: where is the number of the version?`);
  return [...all][0];
}

export function setVersion(file, text, version) {
  versionIn(file, text); // it stops if it isn't there
  return text.replace(PLACES[file], (_, before) => before + version);
}

const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

export function isNewer(version, than) {
  if (!VERSION.test(version)) return false;
  const [a, b] = [version, than].map((v) => v.split(".").map(Number));
  const at = a.findIndex((n, i) => n !== b[i]);
  return at >= 0 && a[at] > b[at];
}

/** One for fixes, one for the next step: 0.9.0 is the first public one, 1.0.0 the first stable one. */
export function nextVersions(now) {
  const [major, minor, patch] = now.split(".").map(Number);
  const step = major > 0 ? `${major}.${minor + 1}.0` : minor < 9 ? "0.9.0" : "1.0.0";
  return [`${major}.${minor}.${patch + 1}`, step];
}

// ---- What the commits say

/** From `git status --porcelain -z`. New files at the top of the project are notes, not a part of AudioFocus. */
export function unsaved(status) {
  const entries = status.split("\0").filter(Boolean), files = [];
  for (let i = 0; i < entries.length; i++) {
    const [state, file] = [entries[i].slice(0, 2), entries[i].slice(3)];
    if (/[RC]/.test(state)) i++; // the next one is the name it had
    if (state !== "??" || file.includes("/")) files.push(file);
  }
  return files;
}

/** What's new, from the first lines of the commits. */
export function notes(subjects) {
  return subjects.filter((s) => !/^Merge /.test(s) && !/^\d+\.\d+\.\d+(:|$)/.test(s)).map((s) => `- ${s}`).join("\n");
}

export function isYes(answer) {
  return ["sì", "si", "s", "yes", "y"].includes((answer ?? "").trim().normalize("NFC").toLowerCase());
}

const missingFrom = (release) => ASSETS.filter((name) => !release?.assets.some((asset) => asset.name === name));

/** Of a version that isn't public. A draft appears before its files: without all of them it isn't ready. */
export function stateOf(release, run) {
  if (!missingFrom(release).length) return "ready";
  return run?.status === "completed" ? "failed" : "building";
}

/** Already written when you're asked for the message: you change it, or keep it. */
export function proposal(version, now) {
  return `${version}: ${version === nextVersions(now)[0] ? "fixes" : "new version"}`;
}

/** What you wrote, with the number once at the start. Null if there's nothing but the number. */
export function messageOf(written, version) {
  const message = written.trim().replace(new RegExp(`^v?${version.replaceAll(".", "\\.")}(?![\\d.])[:\\s]*`), "").replace(/\.$/, "");
  return message ? `${version}: ${message}` : null;
}

// ---- The steps, with a question where you decide

class Stop extends Error {}

const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trimEnd();
const gh = (...args) => execFileSync("gh", args, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trimEnd();
const works = (f) => { try { f(); return true; } catch { return false; } };
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

let typed;
/** What you write, starting from `already`. Null if the Terminal closes. */
async function ask(question, already = "") {
  if (process.stdin.isTTY) {
    const line = createInterface({ input: process.stdin, output: process.stdout });
    return new Promise((done) => {
      line.on("close", () => done(null)); // after an answer it changes nothing
      line.question(`${question} `, (answer) => { done(answer.trim()); line.close(); });
      line.write(already);
    });
  }
  typed ??= createInterface({ input: process.stdin })[Symbol.asyncIterator]();
  process.stdout.write(`${question} `);
  const { value, done } = await typed.next();
  if (done) { console.log(); return null; }
  return value.trim();
}

async function choose(question, already) {
  const answer = await ask(question, already);
  if (answer === null) throw new Stop("nessuna risposta. Non è cambiato niente.");
  return answer;
}

const read = (file) => readFileSync(join(root, file), "utf8");

/** Runs something and shows what it says only if it fails. */
function check(name, command, args, cwd) {
  const began = Date.now();
  return new Promise((done, fail) => {
    execFile(command, args, { cwd, maxBuffer: 1 << 28 }, (error, out, err) => {
      if (error) return fail(new Stop(`${name}: non passa.\n\n${`${out}\n${err}`.trim().split("\n").slice(-60).join("\n")}`));
      console.log(`  ✓ ${name} (${Math.round((Date.now() - began) / 1000)} s)`);
      done();
    });
  });
}

/** The branch on GitHub that ours follows. */
function readyToRelease() {
  if (git("branch", "--show-current") !== "main") throw new Stop("si pubblica solo dal ramo main.");
  const files = unsaved(execFileSync("git", ["status", "--porcelain", "-z"], { cwd: root, encoding: "utf8" }));
  if (files.length) throw new Stop(`ci sono modifiche non salvate in un commit:\n  ${files.join("\n  ")}`);
  if (!works(() => gh("auth", "status"))) throw new Stop("GitHub non risponde, o gh non è collegato: prova `gh auth status`.");
  git("fetch", "--quiet", "--tags", "origin");
  const [remote, ...name] = git("rev-parse", "--abbrev-ref", "main@{upstream}").split("/");
  if (remote !== "origin") throw new Stop("main non segue un ramo di origin.");
  if (git("rev-list", "--count", "main..main@{upstream}") !== "0") throw new Stop("su GitHub ci sono commit che qui mancano: prima `git pull`.");
  return name.join("/");
}

async function runTests() {
  console.log("Provo tutto prima di cominciare:");
  await check("finestre e licenze", "npm", ["run", "build"], here); // first: the app takes dist/ in when it's compiled
  const tests = [
    check("app", "cargo", ["test", "--locked"], join(here, "src-tauri")),
    check("script della pubblicazione", "node", ["--test"], here),
  ];
  const folder = join(root, "tests-local"); // it isn't on GitHub
  const local = existsSync(folder) ? readdirSync(folder).filter((name) => name.endsWith(".test.mjs")).map((name) => join(folder, name)) : [];
  if (local.length) tests.push(check("estensione", "node", ["--test", ...local], root));
  else console.log("  – estensione: qui mancano i suoi test (tests-local/)");
  await Promise.all(tests);
}

async function chooseVersion(now) {
  const two = nextVersions(now);
  console.log(`\nLa versione adesso è ${now}. La prossima:\n  1. ${two[0]}  correzioni\n  2. ${two[1]}`);
  for (;;) {
    const answer = await choose("1, 2 o un altro numero?");
    const version = { 1: two[0], 2: two[1] }[answer] ?? answer;
    if (!isNewer(version, now)) console.log(`Serve un numero più alto di ${now}, per esempio ${two[0]}.`);
    else if (works(() => git("rev-parse", "--verify", "--quiet", `refs/tags/v${version}`))) console.log(`La ${version} esiste già.`);
    else return version;
  }
}

/** The commits that nobody has yet, up to this one: after the last version that is public, not after a draft. */
function newCommits(upTo) {
  const [last] = JSON.parse(gh("release", "list", "--exclude-drafts", "--exclude-pre-releases", "--limit", "1", "--json", "tagName"));
  return git("log", "--no-merges", "--format=%s", last ? `${last.tagName}..${upTo}` : upTo, "--").split("\n").filter(Boolean);
}

async function writeMessage(version, now) {
  const news = notes(newCommits("HEAD")).split("\n");
  console.log(`\nCosa cambia rispetto alla versione pubblica:\n${news.slice(0, 10).join("\n")}${news.length > 10 ? `\n… e altri ${news.length - 10}` : ""}`);
  console.log("\nIl messaggio della versione, in inglese, su una riga. Correggi la proposta o premi Invio:");
  for (;;) {
    const message = messageOf(await choose(">", proposal(version, now)), version);
    if (message) return message;
  }
}

/** The commit with the number, its tag, and both to GitHub: all or nothing. */
function send(version, message, branch) {
  const tag = `v${version}`;
  const before = git("rev-parse", "HEAD");
  try {
    for (const file of VERSION_FILES) writeFileSync(join(root, file), setVersion(file, read(file), version));
    execFileSync("cargo", ["metadata", "--format-version", "1", "--locked"], { cwd: join(here, "src-tauri"), stdio: ["ignore", "ignore", "pipe"] });
    git("commit", "--quiet", "-m", message, "--", ...VERSION_FILES);
    git("tag", tag);
    git("push", "--quiet", "--atomic", "origin", `HEAD:refs/heads/${branch}`, `refs/tags/${tag}`);
  } catch (e) {
    // As it was before: nothing arrived on GitHub
    if (git("rev-parse", "HEAD") !== before) git("reset", "--quiet", before);
    git("checkout", "--quiet", "--", ...VERSION_FILES);
    works(() => git("tag", "-d", tag));
    throw new Stop(`la ${version} non è partita, ed è tutto come prima.\n\n${e.stderr || e.message}`);
  }
}

const releaseOf = (tag) => {
  try {
    return JSON.parse(gh("release", "view", tag, "--json", "isDraft,url,assets,body"));
  } catch (e) {
    if (/release not found/i.test(e.stderr)) return null;
    throw new Stop(`GitHub non risponde: ${e.stderr || e.message}`);
  }
};
const lastRun = (tag) => JSON.parse(gh("run", "list", "--workflow", WORKFLOW, "--branch", tag, "--limit", "1", "--json", "databaseId,status,conclusion,url"))[0];

/** Waits for GitHub to build it. It takes a while: a moment without internet doesn't stop it. */
async function waitForBuild(tag) {
  console.log("\nGitHub costruisce AudioFocus per Mac e Windows: ci vogliono 20-25 minuti.\nPuoi chiudere: `npm run release` riprende da qui.");
  let said = "", missing = 0, silent = 0;
  for (;;) {
    let run;
    try {
      run = lastRun(tag);
      silent = 0;
    } catch (e) {
      if (++silent > 20) throw new Stop(`GitHub non risponde più: ${e.stderr || e.message}`);
    }
    if (run && run.url !== said) console.log(`  ${said = run.url}`);
    if (run?.status === "completed") {
      if (run.conclusion === "success") return;
      throw new Stop(`GitHub non è riuscito a costruirla (${run.conclusion}). Il motivo è qui: ${run.url}\nSe è stato un caso, rilancia \`npm run release\` e scegli di riprovare.`);
    }
    if (!run && !silent && ++missing > 20) throw new Stop(`GitHub non ha cominciato a costruire ${tag}. Controlla la pagina Actions del progetto.`);
    await sleep(15_000);
  }
}

async function publish(version) {
  const tag = `v${version}`;
  const draft = releaseOf(tag);
  const missing = missingFrom(draft);
  if (missing.length) throw new Stop(`alla bozza mancano dei file: ${missing.join(", ")}`);
  let text = draft.body.trim();
  if (!text) { // or you already wrote them on the page of the draft
    const news = notes(newCommits(tag)); // what is in these files: there may be newer commits by now
    text = news.length > NOTES_UP_TO ? news.slice(0, news.lastIndexOf("\n", NOTES_UP_TO)) : news;
    gh("release", "edit", tag, "--notes", text);
  }
  const list = text.split("\n");
  console.log(`\nLa ${version} è pronta, in una bozza che vedi solo tu: ${draft.url}\n\nDa provare (nel browser collegato al tuo GitHub):`);
  for (const asset of draft.assets.filter(({ name }) => /\.(zip|exe)$/.test(name))) console.log(`  ${asset.url}`);
  console.log(`\nCosa c'è di nuovo:\n${list.slice(0, 40).join("\n")}${list.length > 40 ? `\n… e altri ${list.length - 40}, nella pagina` : ""}\n`);
  if (!isYes(await ask(`Pubblico la ${version}?`))) {
    console.log(`Non ho pubblicato niente: la ${version} resta una bozza. Per riprenderla: npm run release`);
    return;
  }
  gh("release", "edit", tag, "--draft=false", "--prerelease=false", "--latest");
  console.log(`La ${version} è pubblica: ${releaseOf(tag).url}`);
}

/** True if this version isn't out yet and you want to go on with it. */
async function goOn(version) {
  const tag = `v${version}`;
  if (!git("ls-remote", "--tags", "origin", `refs/tags/${tag}`)) return false;
  const run = lastRun(tag); // before the release: when a run is over, all its files are there
  const release = releaseOf(tag);
  if (release && !release.isDraft) return false;
  const state = stateOf(release, run);
  console.log(`\nLa ${version} ${{ ready: "è una bozza, non ancora pubblica", building: "si sta costruendo", failed: `non si è costruita: ${run?.url}` }[state]}.`);
  console.log(`  1. ${state === "failed" ? "riprovo a costruirla" : "vado avanti con questa"}\n  2. ne preparo una nuova`);
  for (;;) {
    const answer = await choose("1 o 2?");
    if (answer === "2") return false;
    if (answer !== "1") continue;
    if (state === "failed") {
      try {
        gh("run", "rerun", String(run.databaseId), ...(run.conclusion === "success" ? [] : ["--failed"]));
      } catch (e) { // after 30 days GitHub doesn't
        throw new Stop(`GitHub non la ricostruisce. Rilancia \`npm run release\` e scegli di prepararne una nuova.\n\n${e.stderr || e.message}`);
      }
      await sleep(5000); // or the run still says that it failed
    }
    if (state !== "ready") await waitForBuild(tag);
    return true;
  }
}

async function main() {
  const branch = readyToRelease();
  const now = versionIn("app/package.json", read("app/package.json"));
  if (await goOn(now)) return publish(now);
  await runTests();
  const version = await chooseVersion(now);
  const message = await writeMessage(version, now);
  send(version, message, branch);
  console.log(`\nFatto il commit "${message}", con il tag v${version}.`);
  await waitForBuild(`v${version}`);
  await publish(version);
}

/** For GitHub: the tag and all the files say the same number. */
function sameVersion(tag) {
  const wrong = VERSION_FILES.filter((file) => `v${versionIn(file, read(file))}` !== tag);
  if (wrong.length) throw new Stop(`${tag} isn't the version in ${wrong.join(", ")}`);
}

if (process.argv[1] === import.meta.filename) {
  try {
    if (process.argv[2] === "check") sameVersion(process.argv[3]);
    else await main();
    process.exit(0);
  } catch (e) {
    console.error(`\nFermo: ${e instanceof Stop ? e.message : e.stderr || e.stack}`);
    process.exit(1);
  }
}
