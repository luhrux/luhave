// Generates packaging/THIRD_PARTY_NOTICES.txt: the licenses of everything shipped with Luhave
// (Rust crates linked into the exe, bundled JavaScript, FFmpeg). Run by package-windows.ps1.
//   node scripts/third-party-notices.mjs
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TARGET = "x86_64-pc-windows-msvc";
const isLicense = (f) => /^(licen[cs]e|copying|notice|unlicense)/i.test(f);

function licenseTexts(dir) {
  return readdirSync(dir, { withFileTypes: true })
    .filter((e) => e.isFile() && isLicense(e.name))
    .map((e) => readFileSync(join(dir, e.name), "utf8").replace(/\r\n/g, "\n").trim())
    .filter(Boolean);
}

// ---- Rust crates reachable from the app through normal (not build/dev) dependencies ----
const meta = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET], {
    cwd: root,
    maxBuffer: 1 << 28,
  }),
);
const pkgs = new Map(meta.packages.map((p) => [p.id, p]));
const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
const seen = new Set();
const queue = [meta.packages.find((p) => p.name === "luhave").id];
while (queue.length) {
  const id = queue.pop();
  if (seen.has(id)) continue;
  seen.add(id);
  for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) queue.push(d.pkg);
}
const items = [...seen]
  .map((id) => pkgs.get(id))
  .filter((p) => p.source) // skip Luhave's own crates
  .map((p) => ({ name: p.name, version: p.version, license: p.license ?? "see text", url: p.repository ?? "", texts: licenseTexts(dirname(p.manifest_path)) }));

// ---- JavaScript bundled into the UI ----
const ui = JSON.parse(readFileSync(join(root, "ui/package.json"), "utf8"));
for (const name of [...Object.keys(ui.dependencies), "svelte"]) {
  const dir = join(root, "ui/node_modules", name);
  const p = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  const url = typeof p.repository === "string" ? p.repository : (p.repository?.url ?? "");
  items.push({ name, version: p.version, license: p.license, url, texts: licenseTexts(dir) });
}
items.sort((a, b) => a.name.localeCompare(b.name));

// Copyleft other than file-level MPL must not slip into the exe unnoticed.
const bad = items.filter((i) => /GPL/.test(i.license) && !/\bOR\b/.test(i.license));
if (bad.length) throw new Error("incompatible license: " + bad.map((b) => `${b.name} (${b.license})`).join(", "));

// ---- FFmpeg ----
const sdk = join(root, "third_party/ffmpeg/sdk");
const version = readFileSync(join(sdk, "VERSION"), "utf8").trim();
const conf = execFileSync(join(sdk, "bin/ffmpeg.exe"), ["-hide_banner", "-buildconf"], { encoding: "utf8" });
if (/--enable-(gpl|nonfree)\b/.test(conf)) throw new Error("refusing to package a GPL/nonfree FFmpeg build");
const commit = version.split("-g").pop();

const line = "=".repeat(80);
let out = `LUHAVE - THIRD-PARTY NOTICES

Luhave itself is licensed under MIT OR Apache-2.0. It includes the software below.

${line}
FFmpeg ${version} (avcodec, avformat, avutil, swresample, swscale)
License: GNU LGPL version 3 or later. Copyright (c) the FFmpeg developers.

Luhave uses unmodified FFmpeg libraries as separate DLL files. You may replace them with your
own compatible builds. The full license texts are in licenses\FFmpeg-LGPL-3.0.txt and
licenses\GPL-3.0.txt.

Source code:   https://github.com/FFmpeg/FFmpeg/tree/${commit}
Build scripts: https://github.com/BtbN/FFmpeg-Builds
Binary build:  ${version} win64-lgpl-shared (see scripts/fetch-ffmpeg.ps1 in Luhave's source)

Build configuration (lists the external libraries compiled into these DLLs):
${conf.trim()}

${line}
SUMMARY

${items.map((i) => `${i.name} ${i.version}  [${i.license}]  ${i.url}`).join("\n")}
`;

// Print each distinct license text once, with everything it applies to.
const byText = new Map();
for (const i of items) for (const t of i.texts) byText.set(t, [...(byText.get(t) ?? []), `${i.name} ${i.version}`]);
for (const [text, names] of byText) out += `\n${line}\n${[...new Set(names)].join(", ")}\n${"-".repeat(80)}\n\n${text}\n`;

const missing = items.filter((i) => !i.texts.length);
writeFileSync(join(root, "packaging/THIRD_PARTY_NOTICES.txt"), out.replace(/\r?\n/g, "\r\n"));
console.log(`${items.length} components, ${byText.size} distinct license texts`);
console.log("no license file in package (license id listed in summary): " + missing.map((m) => `${m.name} [${m.license}]`).join(", "));
