// Signs the packages in dist and writes updates.json, where every Luhave looks for newer versions.
// Run by whoever has the secret key, after both packages are built:
//
//   node scripts/sign-update.mjs
//
// It asks for the key's password (once per package). The key is the file LUHAVE_UPDATE_KEY_FILE, or
// .luhave/update.key in your user folder; it must never be in this repository. Publish the packages
// first, then commit and push updates.json: from then on, everyone is told about the version.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const fail = (text) => {
  console.error(text);
  process.exit(1);
};

const version = /^version = "(.+)"/m.exec(readFileSync(join(root, "Cargo.toml"), "utf8"))[1];
const key = process.env.LUHAVE_UPDATE_KEY_FILE ?? join(homedir(), ".luhave", "update.key");
if (!existsSync(key)) fail(`There is no key at ${key}. See "Updates" in DEVELOPMENT.md.`);

// The part of the changelog about this version, as plain text.
const log = readFileSync(join(root, "CHANGELOG.md"), "utf8").replaceAll("\r\n", "\n");
const section = log.split(/^## /m).find((s) => s.startsWith(`[${version}]`));
if (!section) fail(`CHANGELOG.md has nothing about ${version}.`);
const notes = section
  .slice(section.indexOf("\n"))
  .replace(/\n {2,}/g, " ")
  .replace(/^### (.+)$/gm, "$1:")
  .replace(/\*\*|`/g, "")
  .trim();

const base = process.env.LUHAVE_UPDATE_BASE ?? `https://github.com/luhrux/luhave/releases/download/v${version}`;
const packages = {
  "windows-x86_64": `Luhave_${version}_x64-setup.exe`,
  "linux-x86_64": `Luhave_${version}_x86_64.AppImage`,
};
const cli = join(root, "ui", "node_modules", "@tauri-apps", "cli", "tauri.js");
const platforms = {};
for (const [target, name] of Object.entries(packages)) {
  const file = join(root, "dist", name);
  if (!existsSync(file)) fail(`${file} is missing. Build it first.`);
  console.log(`Signing ${name}`);
  rmSync(`${file}.sig`, { force: true });
  const args = [cli, "signer", "sign", "--private-key-path", key, "--app-version", version, file];
  const signed = spawnSync(process.execPath, args, { stdio: ["inherit", "ignore", "inherit"] });
  if (signed.status !== 0 || !existsSync(`${file}.sig`)) fail(`${name} was not signed.`);
  platforms[target] = { signature: readFileSync(`${file}.sig`, "utf8").trim(), url: `${base}/${name}` };
}
const out = process.env.LUHAVE_UPDATE_OUT ?? join(root, "updates.json");
writeFileSync(out, `${JSON.stringify({ version, notes, pub_date: new Date().toISOString(), platforms }, null, 2)}\n`);
console.log(`Wrote ${out}`);
