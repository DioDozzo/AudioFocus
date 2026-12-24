// Makes latest.json, which every AudioFocus reads to know if there is a newer one (src-tauri/src/update.rs).
// Part of .github/workflows/release.yml: node latest.mjs <folder with the files> <version> <owner/repository>
// It stops if a file isn't signed with our key for this version: every AudioFocus would refuse the update.
import { createHash, createPublicKey, verify as isSigned } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

/** What the "Update" button downloads. The names have no version, so the links of the website stay the same. */
const FILES = {
  "darwin-aarch64": "AudioFocus-mac-apple-silicon.app.tar.gz",
  "windows-x86_64": "AudioFocus-windows-setup.exe",
};

const base64 = (text) => Buffer.from(text, "base64");
/** The second line of a key, or the lines of a signature. Both are base64 of a small text, made by minisign. */
const lines = (text) => base64(text).toString("utf8").split("\n");

/** The same checks as the app (tauri-plugin-updater, with requireSignedVersion). Throws if one fails. */
export function verify(data, signature, pubkey, version) {
  const key = createPublicKey({
    key: Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), base64(lines(pubkey)[1]).subarray(10)]),
    format: "der",
    type: "spki",
  });
  const [, first, comment = "", second = ""] = lines(signature);
  const signed = base64(first ?? "").subarray(10);
  const trusted = comment.replace(/^trusted comment: /, "");
  const ours = isSigned(null, createHash("blake2b512").update(data).digest(), key, signed)
    && isSigned(null, Buffer.concat([signed, Buffer.from(trusted)]), key, base64(second));
  if (!ours) throw new Error("the signature isn't of our key, or the file changed after it");
  const of = trusted.split("\t").find((field) => field.startsWith("version:"))?.slice("version:".length);
  if (of !== version) throw new Error(`signed for ${of ? `version ${of}` : "no version"}, not for ${version}`);
}

export function latest(folder, version, repository, pubkey) {
  const platforms = {};
  for (const [platform, file] of Object.entries(FILES)) {
    for (const name of [file, `${file}.sig`]) if (!existsSync(join(folder, name))) throw new Error(`${name} is missing`);
    const signature = readFileSync(join(folder, `${file}.sig`), "utf8");
    try {
      verify(readFileSync(join(folder, file)), signature, pubkey, version);
    } catch (e) {
      throw new Error(`${file}: ${e.message}`);
    }
    platforms[platform] = { url: `https://github.com/${repository}/releases/download/v${version}/${file}`, signature };
  }
  return { version, platforms };
}

if (process.argv[1] === import.meta.filename) {
  const [folder, version, repository] = process.argv.slice(2);
  const { pubkey } = JSON.parse(readFileSync(join(import.meta.dirname, "src-tauri/tauri.conf.json"), "utf8")).plugins.updater;
  try {
    writeFileSync(join(folder, "latest.json"), `${JSON.stringify(latest(folder, version, repository, pubkey), null, 2)}\n`);
    console.log(`latest.json: ${version}, signed with our key`);
  } catch (e) {
    console.error(`Stopped: ${e.message}`);
    process.exit(1);
  }
}
