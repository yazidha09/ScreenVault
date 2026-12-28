// Puts together what a GitHub release needs, after `npm run tauri build` with the signing key set:
// the installer, the portable zip, `latest.json` for the updater in ScreenVault, and the release notes with
// the fingerprints.
//
//   node scripts/release.mjs [--bundle <folder with the installer>] [--out <folder>] [--base <download address>]
//
// The release notes are the CHANGELOG entry of this version; the updater also gets the few versions before it,
// so that someone who skipped one sees all that is new. Nothing is uploaded.

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { writeManifests } from "./winget.mjs";

const root = path.resolve(import.meta.dirname, "..");
const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : fallback;
};
const config = JSON.parse(fs.readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8"));
const version = arg("version", config.version);
const product = config.productName;
const repository = config.bundle.homepage;

// Where Cargo builds: `.cargo/config.toml` may move it out of the project.
const local = path.join(root, ".cargo", "config.toml");
const moved = fs.existsSync(local) && fs.readFileSync(local, "utf8").match(/target-dir\s*=\s*"([^"]+)"/);
const target = moved ? moved[1] : path.join(root, "target");
const bundle = arg("bundle", path.join(target, "release", "bundle", "nsis"));
const setup = `${product}_${version}_x64-setup.exe`;
const signature = path.join(bundle, `${setup}.sig`);
if (!fs.existsSync(signature)) {
  console.error(`${signature} is missing. Build with TAURI_SIGNING_PRIVATE_KEY set.`);
  process.exit(1);
}

const changelog = fs.readFileSync(path.join(root, "CHANGELOG.md"), "utf8").replace(/\r\n/g, "\n");
const entries = changelog
  .split(/^## /m)
  .slice(1)
  .map((part) => ({ version: part.slice(0, part.indexOf("\n")).trim(), text: part.slice(part.indexOf("\n") + 1) }));
const at = entries.findIndex((e) => e.version === version);
if (at < 0) {
  console.error(`CHANGELOG.md has no entry for ${version}.`);
  process.exit(1);
}
// Plain text: ScreenVault shows it as text. Lines that were wrapped are joined.
const plain = (text) =>
  text
    .trim()
    .replace(/\n {2}/g, " ")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/[*`]/g, "");
const notes = plain(entries[at].text);

// The updater shows what is new since the version someone has, so it gets the last few versions, each under
// "Version x.y.z". 0.8.2 was the first that could update itself: nobody updates from an older one.
const newer = (a, b) => {
  const [x, y] = [a, b].map((v) => v.split(".").map((n) => Number.parseInt(n, 10) || 0));
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  return false;
};
const updaterNotes = entries
  .slice(at, at + 6)
  .filter((e) => newer(e.version, "0.8.2"))
  .map((e) => `Version ${e.version}\n${plain(e.text)}`)
  .join("\n\n");

const out = arg("out", path.join(os.homedir(), "Downloads", `${product} ${version}`));
fs.mkdirSync(out, { recursive: true });
fs.copyFileSync(path.join(bundle, setup), path.join(out, setup));
const sha256 = (file) => createHash("sha256").update(fs.readFileSync(file)).digest("hex").toUpperCase();
const hash = sha256(path.join(out, setup));

// The portable copy: the program the installer carries, with portable.txt beside it (see
// src-tauri/src/portable.rs), in a folder of its own so that unpacking does not scatter files.
const portable = `${product}_${version}_x64-portable.zip`;
const program = path.join(target, "release", "screenvault.exe");
if (Math.abs(fs.statSync(program).mtimeMs - fs.statSync(path.join(bundle, setup)).mtimeMs) > 30 * 60_000) {
  console.error(`${program} was not built with the installer. Build again.`);
  process.exit(1);
}
const stage = fs.mkdtempSync(path.join(os.tmpdir(), "screenvault-portable-"));
const folder = path.join(stage, product);
fs.mkdirSync(path.join(folder, "runtime"), { recursive: true });
fs.copyFileSync(program, path.join(folder, `${product}.exe`));
const runtime = path.join(root, "src-tauri", "runtime");
for (const file of fs.readdirSync(runtime)) fs.copyFileSync(path.join(runtime, file), path.join(folder, "runtime", file));
fs.copyFileSync(path.join(root, "LICENSE"), path.join(folder, "LICENSE.txt"));
fs.copyFileSync(path.join(root, "THIRD-PARTY-NOTICES.txt"), path.join(folder, "THIRD-PARTY-NOTICES.txt"));
fs.copyFileSync(path.join(root, "scripts", "portable.txt"), path.join(folder, "portable.txt"));
fs.rmSync(path.join(out, portable), { force: true });
// The tar of Windows writes zip files; another tar on the PATH may not.
const tar = path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
execFileSync(tar, ["-a", "-c", "-f", path.join(out, portable), "-C", stage, product]);
fs.rmSync(stage, { recursive: true, force: true });
const portableHash = sha256(path.join(out, portable));

const base = arg("base", `${repository}/releases/download/v${version}`);
const latest = {
  version,
  notes: updaterNotes || notes,
  pub_date: new Date().toISOString(),
  platforms: { "windows-x86_64": { signature: fs.readFileSync(signature, "utf8").trim(), url: `${base}/${setup}` } },
};
fs.writeFileSync(path.join(out, "latest.json"), `${JSON.stringify(latest, null, 2)}\n`);

const releaseNotes = `${notes}

### How to install or update

1. Download **${setup}** below. If you have ScreenVault 0.8.2 or newer, it offers the update by itself.
2. Open it. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**. [Why this appears](${repository}#before-you-install)
3. Follow the steps. Your screenshots and settings stay.

**Portable:** download **${portable}**, unpack it anywhere, a USB drive too, and open ScreenVault.exe. Everything stays in its Data folder, and nothing is installed.

For Windows 11, or Windows 10 version 2004 and newer (64-bit).

If something does not work, please [tell me](${repository}/issues/new?template=bug_report.yml).

<details><summary>Fingerprints of the files (SHA-256)</summary>

${setup}: \`${hash}\`

${portable}: \`${portableHash}\`

</details>
`;
fs.writeFileSync(path.join(out, "release-notes.txt"), releaseNotes);
// For winget: the same installer, so the same fingerprint once it is published on GitHub.
const today = new Date().toISOString().slice(0, 10);
const winget = writeManifests({ version, setup: path.join(out, setup), out: path.join(out, "winget"), date: today });
console.log(
  `Ready in ${out}:\n  ${setup}\n  ${portable}\n  latest.json\n  release-notes.txt\n  ${path.relative(out, winget.folder)}\nSHA-256 ${hash}`,
);
