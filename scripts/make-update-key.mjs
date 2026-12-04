// Run once: makes the key pair that updates are signed with, and puts the public half into
// .cargo/config.toml. The secret half stays in .luhave/update.key in your user folder.
//
//   node scripts/make-update-key.mjs
//
// Keep a copy of that file and its password somewhere safe. Without them, no copy of Luhave out there
// accepts another update. Whoever else has both can send updates to everyone.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const key = process.env.LUHAVE_UPDATE_KEY_FILE ?? join(homedir(), ".luhave", "update.key");
const config = process.env.LUHAVE_CARGO_CONFIG ?? join(root, ".cargo", "config.toml");
const before = readFileSync(config, "utf8");
const line = /^LUHAVE_UPDATE_KEY = ".*"$/m;
if (!line.test(before)) throw new Error(`no line LUHAVE_UPDATE_KEY in ${config}`);

if (existsSync(key)) {
  console.log(`There is a key already: ${key}`);
} else {
  mkdirSync(dirname(key), { recursive: true });
  console.log("Choose a password for the key. Nothing appears while you type.");
  const cli = join(root, "ui", "node_modules", "@tauri-apps", "cli", "tauri.js");
  const args = [cli, "signer", "generate", "--write-keys", key];
  const made = spawnSync(process.execPath, args, { stdio: ["inherit", "inherit", "inherit"] });
  if (made.status !== 0 || !existsSync(`${key}.pub`)) {
    console.error("The key was not made.");
    process.exit(1);
  }
}
const publicKey = readFileSync(`${key}.pub`, "utf8").trim();
writeFileSync(config, before.replace(line, `LUHAVE_UPDATE_KEY = "${publicKey}"`));
console.log(`\nDone. Now copy ${key} to a safe place (for example a USB stick), and remember the password.`);
