// Generates packaging/THIRD_PARTY_NOTICES.txt: the licenses of everything shipped with Luhave
// (Rust crates linked into the exe, bundled JavaScript, FFmpeg). Run by the package scripts.
//   node scripts/third-party-notices.mjs
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const windows = process.platform === "win32";
const TARGET = windows ? "x86_64-pc-windows-msvc" : "x86_64-unknown-linux-gnu";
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
const version = readFileSync(join(sdk, "VERSION"), "utf8").trim().replace("-linux", "");
const conf = execFileSync(join(sdk, windows ? "bin/ffmpeg.exe" : "bin/ffmpeg"), ["-hide_banner", "-buildconf"], { encoding: "utf8" });
if (/--enable-(gpl|nonfree)\b/.test(conf)) throw new Error("refusing to package a GPL/nonfree FFmpeg build");
if (!/--disable-autodetect\b/.test(conf)) throw new Error("not Luhave's own FFmpeg build; run scripts/fetch-ffmpeg.ps1");
// Everything inside the DLLs: name, repository, commit (written by build-ffmpeg.sh).
const parts = readFileSync(join(sdk, "licenses/VERSIONS.txt"), "utf8").trim().split("\n").map((l) => l.split(" "));
// License texts by file name; every library in the build must have one.
const ffTexts = readdirSync(join(sdk, "licenses"))
  .filter((f) => f !== "VERSIONS.txt" && f !== "FFmpeg.txt")
  .map((f) => [f.replace(/\.txt$/, ""), readFileSync(join(sdk, "licenses", f), "utf8").replace(/\r\n/g, "\n").trim()]);
for (const [name] of parts)
  if (name !== "ffmpeg" && !ffTexts.some(([n, t]) => n.toLowerCase() === name && t)) throw new Error("no license text for " + name);
for (const [, flag] of conf.matchAll(/--enable-(lib\w+)/g))
  // libdrm is not inside: it comes from the Linux system.
  if (!["libvpl", "libsvtav1", "libdav1d", ...(windows ? [] : ["libdrm"])].includes(flag)) throw new Error("no license handling for " + flag);

const line = "=".repeat(80);
let out = `LUHAVE - THIRD-PARTY NOTICES

Luhave itself is licensed under MIT OR Apache-2.0. It includes the software below.

${line}
FFmpeg ${version} (avcodec, avformat, avutil, swresample, swscale)
License: GNU LGPL version 2.1 or later. Copyright (c) the FFmpeg developers.

Luhave uses unmodified FFmpeg libraries as separate files. You may replace them with your
own compatible builds. The full license text is in ${windows ? "licenses/" : ""}FFmpeg-LGPL-2.1.txt.

The complete source code and the build script${windows ? ", next to the same binaries" : " (for Linux: scripts/build-ffmpeg-linux.sh in Luhave's source code)"}:
https://github.com/luhrux/luhave/releases/tag/ffmpeg-${version}
${windows ? "" : "\nThe folder libraries has the licenses of the other libraries in this package.\n"}
These libraries contain the following software. The license texts follow below.
${parts.map(([name, url, commit]) => `${name}  ${url}  ${commit}`).join("\n")}
${windows ? "MinGW-w64 and GCC runtime code, added by the compiler (GCC: with the GCC Runtime Library Exception)" : ""}

Build configuration:
${conf.trim()}
${ffTexts.map(([name, text]) => `\n${line}\n${name} (part of the FFmpeg libraries)\n${"-".repeat(80)}\n\n${text}\n`).join("")}
${line}
SUMMARY

${items.map((i) => `${i.name} ${i.version}  [${i.license}]  ${i.url}`).join("\n")}
`;

// Print each distinct license text once, with everything it applies to.
const byText = new Map();
for (const i of items) for (const t of i.texts) byText.set(t, [...(byText.get(t) ?? []), `${i.name} ${i.version}`]);
for (const [text, names] of byText) out += `\n${line}\n${[...new Set(names)].join(", ")}\n${"-".repeat(80)}\n\n${text}\n`;

const missing = items.filter((i) => !i.texts.length);
writeFileSync(join(root, "packaging/THIRD_PARTY_NOTICES.txt"), windows ? out.replace(/\r?\n/g, "\r\n") : out);
console.log(`${items.length} components, ${byText.size} distinct license texts`);
console.log("no license file in package (license id listed in summary): " + missing.map((m) => `${m.name} [${m.license}]`).join(", "));
