// The scripts of a release: npm run release (release.mjs) and what the "Update" button downloads (latest.mjs)
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { latest, verify } from "./latest.mjs";
import { isNewer, isYes, messageOf, nextVersions, notes, proposal, setVersion, stateOf, unsaved, versionIn, ASSETS, VERSION_FILES } from "./release.mjs";

const root = join(import.meta.dirname, "..");

test("the two numbers it proposes", () => {
  assert.deepEqual(nextVersions("0.3.0"), ["0.3.1", "0.9.0"], "the first public one is 0.9.0");
  assert.deepEqual(nextVersions("0.9.0"), ["0.9.1", "1.0.0"]);
  assert.deepEqual(nextVersions("0.9.12"), ["0.9.13", "1.0.0"]);
  assert.deepEqual(nextVersions("1.0.3"), ["1.0.4", "1.1.0"]);
});

test("a number you write must be higher", () => {
  assert.ok(isNewer("0.10.0", "0.9.9") && isNewer("1.0.0", "0.9.9") && isNewer("0.3.1", "0.3.0"));
  for (const no of ["0.3.0", "0.2.9", "v0.4.0", "0.4", "0.4.0-beta", "01.0.0", "", "1.0.0 "]) assert.ok(!isNewer(no, "0.3.0"), no);
});

test("the number changes everywhere, and nothing else does", () => {
  for (const file of VERSION_FILES) {
    const text = readFileSync(join(root, file), "utf8");
    const before = versionIn(file, text);
    const changed = setVersion(file, text, "12.34.56");
    assert.equal(versionIn(file, changed), "12.34.56", file);
    assert.equal(setVersion(file, changed, before), text, `${file}: back to what it was`);
    const lines = text.split("\n");
    const different = changed.split("\n").filter((line, i) => line !== lines[i]);
    assert.equal(different.length, file.endsWith("package-lock.json") ? 2 : 1, file);
  }
  assert.throws(() => setVersion("app/src-tauri/Cargo.toml", "[package]\n", "1.0.0"), /Cargo\.toml/);
});

test("all the files have the same number now", () => {
  const all = new Set(VERSION_FILES.map((file) => versionIn(file, readFileSync(join(root, file), "utf8"))));
  assert.equal(all.size, 1, [...all].join(", "));
});

test("what isn't in a commit", () => {
  assert.deepEqual(unsaved(" M app/src/main.ts\0?? IDEAS.md\0?? app/new.rs\0?? notes/\0"), ["app/src/main.ts", "app/new.rs", "notes/"],
    "a new file at the top is a note, not a part of AudioFocus");
  assert.deepEqual(unsaved("R  app/b.ts\0app/a.ts\0D  LICENSE\0"), ["app/b.ts", "LICENSE"]);
  assert.deepEqual(unsaved(""), []);
});

test("the notes: no merges, no numbers of versions", () => {
  assert.equal(notes(["The music stops", "Merge guide 35: calls", "0.9.1: fixes for calls", "Merge branch 'x'", "0.9.1", "2 videos at once"]),
    "- The music stops\n- 2 videos at once");
  assert.equal(notes([]), "");
});

test("only a yes is a yes", () => {
  for (const yes of ["sì", "Sì", "si", "s", " SI ", "yes", "y", "si\u0300"]) assert.ok(isYes(yes), yes);
  for (const no of ["", "no", "n", "forse", "sicuro?", null, undefined]) assert.ok(!isYes(no), String(no));
});

test("the message of a version", () => {
  assert.equal(proposal("0.9.1", "0.9.0"), "0.9.1: fixes");
  assert.equal(proposal("0.9.0", "0.3.0"), "0.9.0: new version");
  assert.equal(proposal("1.0.0", "0.9.0"), "1.0.0: new version");
  for (const written of ["0.9.1: calls pause the music", "calls pause the music.", " v0.9.1 calls pause the music "]) {
    assert.equal(messageOf(written, "0.9.1"), "0.9.1: calls pause the music", "the number is always there, once");
  }
  assert.equal(messageOf("0.9.10 and more", "0.9.1"), "0.9.1: 0.9.10 and more", "another number is part of the message");
  for (const nothing of ["", "  ", "0.9.1:", "0.9.1"]) assert.equal(messageOf(nothing, "0.9.1"), null, "a number alone says nothing");
});

test("where a version that isn't out yet is", () => {
  const draft = (...names) => ({ isDraft: true, assets: names.map((name) => ({ name })) });
  const failed = { status: "completed", conclusion: "failure" }, going = { status: "in_progress", conclusion: "" };
  assert.equal(stateOf(draft(...ASSETS), failed), "ready", "it has all its files");
  assert.equal(stateOf(null, going), "building");
  assert.equal(stateOf(null, undefined), "building", "GitHub hasn't started yet");
  assert.equal(stateOf(null, failed), "failed");
  assert.equal(stateOf(draft("latest.json"), going), "building", "the files are arriving");
  assert.equal(stateOf(draft("latest.json"), failed), "failed", "they stopped halfway");
  assert.equal(stateOf(draft(), { status: "completed", conclusion: "success" }), "failed", "someone took them away");
});

// A key and a signature as Tauri writes them (minisign)
function signer() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const id = Buffer.from("12345678");
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32);
  const b64 = (data) => Buffer.from(data).toString("base64");
  return {
    pubkey: b64(`untrusted comment: minisign public key\n${b64(Buffer.concat([Buffer.from("Ed"), id, raw]))}\n`),
    sign(data, version) {
      const signature = sign(null, createHash("blake2b512").update(data).digest(), privateKey);
      const comment = `timestamp:1\tfile:x${version ? `\tversion:${version}` : ""}`;
      const all = sign(null, Buffer.concat([signature, Buffer.from(comment)]), privateKey);
      return b64(`untrusted comment: signature from tauri secret key\n${b64(Buffer.concat([Buffer.from("ED"), id, signature]))}\ntrusted comment: ${comment}\n${b64(all)}\n`);
    },
  };
}

test("only files signed with our key, for this version", () => {
  const ours = signer(), data = Buffer.from("AudioFocus");
  verify(data, ours.sign(data, "0.9.1"), ours.pubkey, "0.9.1");
  assert.throws(() => verify(Buffer.from("AudioFocuz"), ours.sign(data, "0.9.1"), ours.pubkey, "0.9.1"), /signature/);
  assert.throws(() => verify(data, signer().sign(data, "0.9.1"), ours.pubkey, "0.9.1"), /signature/, "another key");
  assert.throws(() => verify(data, ours.sign(data, "0.9.0"), ours.pubkey, "0.9.1"), /0\.9\.0/, "signed for another version");
  assert.throws(() => verify(data, ours.sign(data), ours.pubkey, "0.9.1"), /version/, "it doesn't say for which version");
  const changed = Buffer.from(Buffer.from(ours.sign(data, "0.9.0"), "base64").toString().replace("version:0.9.0", "version:0.9.1")).toString("base64");
  assert.throws(() => verify(data, changed, ours.pubkey, "0.9.1"), /signature/, "the version is signed too");
});

test("what the app reads to update", () => {
  const folder = mkdtempSync(join(tmpdir(), "latest-"));
  try {
    const ours = signer();
    const files = { "darwin-aarch64": "AudioFocus-mac-apple-silicon.app.tar.gz", "windows-x86_64": "AudioFocus-windows-setup.exe" };
    for (const file of Object.values(files)) {
      writeFileSync(join(folder, file), file);
      writeFileSync(join(folder, `${file}.sig`), ours.sign(file, "0.9.1"));
    }
    const made = latest(folder, "0.9.1", "someone/AudioFocus", ours.pubkey);
    assert.equal(made.version, "0.9.1");
    for (const [platform, file] of Object.entries(files)) {
      assert.deepEqual(made.platforms[platform], {
        url: `https://github.com/someone/AudioFocus/releases/download/v0.9.1/${file}`,
        signature: readFileSync(join(folder, `${file}.sig`), "utf8"),
      });
    }
    assert.throws(() => latest(folder, "0.9.2", "someone/AudioFocus", ours.pubkey), /0\.9\.1/);
    rmSync(join(folder, `${files["windows-x86_64"]}.sig`));
    assert.throws(() => latest(folder, "0.9.1", "someone/AudioFocus", ours.pubkey), /setup\.exe\.sig/, "a file is missing");
  } finally {
    rmSync(folder, { recursive: true });
  }
});
