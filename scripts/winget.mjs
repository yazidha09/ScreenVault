// Writes the manifests that winget (Windows Package Manager) needs for a release, so that people can run
// `winget install yazidha09.ScreenVault`. They go into a pull request to github.com/microsoft/winget-pkgs,
// in the folder manifests/y/yazidha09/ScreenVault/<version>. Nothing is uploaded here.
//
//   node scripts/winget.mjs [--setup <installer>] [--out <folder>] [--date YYYY-MM-DD]
//
// The installer must be the one published on GitHub: its fingerprint goes into the manifest.

import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const arg = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : fallback;
};

export function writeManifests({ version, setup, out, date }) {
  const config = JSON.parse(fs.readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8"));
  const product = config.productName;
  const publisher = config.bundle.publisher;
  const repository = config.bundle.homepage;
  const id = `${publisher}.${product}`;
  const sha256 = createHash("sha256").update(fs.readFileSync(setup)).digest("hex").toUpperCase();
  const file = path.basename(setup);
  const schema = (type) => `# yaml-language-server: $schema=https://aka.ms/winget-manifest.${type}.1.28.0.schema.json`;
  const common = `PackageIdentifier: ${id}\nPackageVersion: ${version}`;

  const manifests = {
    [`${id}.yaml`]: `${schema("version")}

${common}
DefaultLocale: en-US
ManifestType: version
ManifestVersion: 1.28.0
`,
    [`${id}.installer.yaml`]: `${schema("installer")}

${common}
InstallerLocale: en-US
MinimumOSVersion: 10.0.19041.0
InstallerType: nullsoft
Scope: user
InstallModes:
- interactive
- silent
- silentWithProgress
UpgradeBehavior: install
ReleaseDate: ${date}
AppsAndFeaturesEntries:
- DisplayName: ${product}
  Publisher: ${publisher}
  ProductCode: ${product}
Installers:
- Architecture: x64
  InstallerUrl: ${repository}/releases/download/v${version}/${file}
  InstallerSha256: ${sha256}
ManifestType: installer
ManifestVersion: 1.28.0
`,
    [`${id}.locale.en-US.yaml`]: `${schema("defaultLocale")}

${common}
PackageLocale: en-US
Publisher: ${publisher}
PublisherUrl: https://github.com/${publisher}
PublisherSupportUrl: ${repository}/issues
PrivacyUrl: ${repository}/blob/main/PRIVACY.md
Author: ${publisher}
PackageName: ${product}
PackageUrl: ${repository}
License: MIT
LicenseUrl: ${repository}/blob/main/LICENSE
Copyright: ${config.bundle.copyright}
ShortDescription: Fast, private screenshots for Windows, found again by the text in them.
Description: |-
  ScreenVault takes screenshots with one key, keeps them in one place on your computer, and finds them again by
  the words in them, typing mistakes and all. It draws and blurs, hides private info, records the screen, captures
  long pages, pins screenshots to the screen and makes PDFs. It works offline: no account, no cloud, no tracking.
Moniker: screenvault
Tags:
- screenshot
- screenshot-tool
- snipping-tool
- screen-capture
- screen-recorder
- ocr
- privacy
- offline
ReleaseNotesUrl: ${repository}/releases/tag/v${version}
ManifestType: defaultLocale
ManifestVersion: 1.28.0
`,
    [`${id}.locale.fr-FR.yaml`]: `${schema("locale")}

${common}
PackageLocale: fr-FR
ShortDescription: Des captures d'écran rapides et privées pour Windows, retrouvées grâce au texte qu'elles contiennent.
Description: |-
  ScreenVault fait des captures d'une seule touche, les garde au même endroit sur votre ordinateur et les retrouve
  grâce aux mots qu'elles contiennent, même avec des fautes de frappe. Il dessine et floute, cache les infos privées,
  enregistre l'écran, capture les longues pages, épingle des captures à l'écran et fait des PDF. Il marche hors ligne :
  pas de compte, pas de cloud, pas de pistage.
ManifestType: locale
ManifestVersion: 1.28.0
`,
  };
  const folder = path.join(out, "manifests", publisher[0].toLowerCase(), publisher, product, version);
  fs.mkdirSync(folder, { recursive: true });
  for (const [name, text] of Object.entries(manifests)) fs.writeFileSync(path.join(folder, name), text);
  return { folder, sha256 };
}

if (import.meta.url === `file:///${process.argv[1].replace(/\\/g, "/")}` || process.argv[1]?.endsWith("winget.mjs")) {
  const config = JSON.parse(fs.readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8"));
  const version = arg("version", config.version);
  const product = config.productName;
  const release = path.join(os.homedir(), "Downloads", `${product} ${version}`);
  const setup = arg("setup", path.join(release, `${product}_${version}_x64-setup.exe`));
  if (!fs.existsSync(setup)) {
    console.error(`${setup} is missing.`);
    process.exit(1);
  }
  const date = arg("date", new Date().toISOString().slice(0, 10));
  const { folder, sha256 } = writeManifests({ version, setup, out: arg("out", path.join(release, "winget")), date });
  console.log(`winget manifests in ${folder}\nSHA-256 ${sha256}`);
}
