#!/usr/bin/env node
// New AlphaDisk version: bumps the number, tags it in git, builds, installs and publishes it.
//
//   node scripts/release.mjs              → 0.3.0 → 0.3.1 (patch, the default)
//   node scripts/release.mjs --minor      → 0.3.0 → 0.4.0
//   node scripts/release.mjs --major      → 0.3.0 → 1.0.0
//   node scripts/release.mjs --misma      → rebuilds the current version without bumping it
//
// Steps: 1) bumps `version` in package.json, src-tauri/tauri.conf.json, src-tauri/Cargo.toml and Cargo.lock;
// 2) commit "Versión X" (only those files) and annotated tag vX; 3) builds; 4) installs
// (scripts/install.mjs); 5) publishes it (app-versions: pushes main and the tag by name, never --all or --tags, and
// writes the version in the versions repo, so the other computer updates itself). Before step 1 it asks
// app-versions whether this version may be made here (on main, not behind GitHub, the tag free). If the build or
// the install fails, it undoes the commit and tag it created (local and freshly made) and leaves the files as they
// were. If only publishing fails, the version stays installed and the command to retry is printed.
//
// If `src-tauri/target/release/alphadisk(.exe)` is open (an old AlphaDisk running from there),
// it can't be overwritten: it builds into `src-tauri/target/prueba` and installs from there.
// Works on Windows (build-release.bat) and Linux (build-release.sh).
import { execFileSync, execSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { APP_ID, runVersionsTool, versionsTool } from "./app-versions.mjs";

/** Next version: patch, minor or major. */
function bumpVersion(version, kind) {
  const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(String(version).trim());
  if (!m) throw new Error(`Versión inválida: ${version}`);
  let [maj, min, pat] = m.slice(1).map(Number);
  if (kind === "major") [maj, min, pat] = [maj + 1, 0, 0];
  else if (kind === "minor") [min, pat] = [min + 1, 0];
  else pat += 1;
  return `${maj}.${min}.${pat}`;
}

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const main = path.join(repo, "src-tauri", "target");
const git = (...args) => execFileSync("git", args, { cwd: repo, encoding: "utf8" }).trim();
const exeName = process.platform === "win32" ? "alphadisk.exe" : "alphadisk";

/** Is a program running from this .exe? (an .exe in use can't be opened for writing). */
function inUse(file) {
  if (!fs.existsSync(file)) return false;
  try {
    fs.closeSync(fs.openSync(file, "r+"));
    return false;
  } catch (e) {
    // ETXTBSY: Linux, a running binary.
    return e.code === "EBUSY" || e.code === "EPERM" || e.code === "EACCES" || e.code === "ETXTBSY";
  }
}

// --- 1) New version ---
const flag = process.argv.slice(2).find((a) => a.startsWith("--")) ?? "--patch";
const kind = { "--patch": "patch", "--minor": "minor", "--major": "major", "--misma": null }[flag];
if (kind === undefined) {
  console.error(`Opción desconocida: ${flag}. Usar --patch (por defecto), --minor, --major o --misma.`);
  process.exit(1);
}
const conf = path.join(repo, "src-tauri", "tauri.conf.json");
const current = JSON.parse(fs.readFileSync(conf, "utf8")).version;
const version = kind ? bumpVersion(current, kind) : current;

const FILES = {
  "package.json": (s) => s.replace(/("version":\s*")[^"]+(")/, `$1${version}$2`),
  "src-tauri/tauri.conf.json": (s) => s.replace(/("version":\s*")[^"]+(")/, `$1${version}$2`),
  "src-tauri/Cargo.toml": (s) => s.replace(/^(version\s*=\s*")[^"]+(")/m, `$1${version}$2`),
  "src-tauri/Cargo.lock": (s) => s.replace(/(name = "alphadisk"\r?\nversion = ")[^"]+(")/, `$1${version}$2`),
};
const backup = {};
let bumped = false;

function undo() {
  if (!bumped) return;
  console.log(`\nDeshaciendo la versión ${version} (commit y tag recién creados)…`);
  try {
    git("tag", "-d", `v${version}`);
  } catch {
    /* it was no longer there */
  }
  try {
    if (git("log", "-1", "--format=%s") === `Versión ${version}`) git("reset", "--soft", "HEAD~1");
    git("restore", "--staged", ...Object.keys(FILES));
  } catch {
    /* it still has the files */
  }
  for (const [f, text] of Object.entries(backup)) fs.writeFileSync(path.join(repo, f), text);
  console.log(`Quedó en ${current}.`);
}

if (kind) {
  try {
    git("rev-parse", "-q", "--verify", `refs/tags/v${version}`);
    console.error(`Ya existe el tag v${version}. Revisar la versión en src-tauri/tauri.conf.json.`);
    process.exit(1);
  } catch {
    /* doesn't exist: fine */
  }
  // Making a version publishes it (app-versions): before touching anything, may this version be made here?
  // Without app-versions set up on this computer, no version.
  if (!versionsTool("publish.mjs")) {
    console.error("Falta el repo de versiones en esta PC (app-versions): clonarlo y correr `node bin/setup.mjs`. No se cambió nada.");
    process.exit(1);
  }
  if (runVersionsTool("publish.mjs", [APP_ID, "--preflight", "--version", version, "--repo", repo]) !== 0) {
    console.error("\nNo se sacó la versión. No se cambió nada.");
    process.exit(1);
  }
  const dirty = git("status", "--porcelain").split("\n").filter(Boolean);
  if (dirty.length) {
    console.log(`Ojo: hay ${dirty.length} cambios sin commitear. Quedan afuera del commit de la versión, pero el exe se compila con ellos.`);
  }
  for (const [f, change] of Object.entries(FILES)) {
    const p = path.join(repo, f);
    backup[f] = fs.readFileSync(p, "utf8");
    fs.writeFileSync(p, change(backup[f]));
  }
  git("add", "--", ...Object.keys(FILES));
  git("commit", "-q", "-m", `Versión ${version}`, "-m", `Sube de ${current} a ${version}.`, "--", ...Object.keys(FILES));
  git("tag", "-a", `v${version}`, "-m", `AlphaDisk ${version}`);
  bumped = true;
  console.log(`Versión ${current} → ${version} (commit y tag v${version}).`);
} else {
  console.log(`Se recompila la misma versión: ${version}.`);
}

// --- 2) Build and install ---
try {
  const target = inUse(path.join(main, "release", exeName)) ? path.join(main, "prueba") : main;
  if (target !== main) console.log(`target/release/${exeName} está abierto: se compila en ${target}.`);
  console.log(`Compilando AlphaDisk ${version}…\n`);
  const env = { ...process.env, CARGO_TARGET_DIR: target };
  // Rust installed outside the PATH (~/.cargo/bin).
  env.PATH = `${path.join(process.env.USERPROFILE ?? os.homedir(), ".cargo", "bin")}${path.delimiter}${env.PATH ?? env.Path ?? ""}`;
  execSync("npx tauri build --no-bundle", { cwd: repo, env, stdio: "inherit" });
  execSync(`node "${path.join(repo, "scripts", "install.mjs")}" --desde "${path.join(target, "release")}"`, { cwd: repo, stdio: "inherit" });
} catch (e) {
  undo();
  console.error(`\nNo se pudo compilar o instalar: ${e.message ?? e}`);
  process.exit(1);
}

// --- 3) Publish: push main and the tag, and write the version in app-versions ---
// Already installed here: if publishing fails, the version stays (no undo) and can be published again.
if (kind && runVersionsTool("publish.mjs", [APP_ID, "--version", version, "--repo", repo]) !== 0) {
  console.error(
    `\nAlphaDisk ${version} quedó instalada en esta PC pero no se publicó. Para reintentar:\n` +
      `  node "${versionsTool("publish.mjs")}" ${APP_ID} --version ${version} --repo "${repo}"`,
  );
  process.exit(1);
}
