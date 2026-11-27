#!/usr/bin/env node
// Installs the freshly built AlphaDisk into a per-version folder and points the shortcuts there.
//
// Windows:
// - Copies alphadisk.exe to %LOCALAPPDATA%\AlphaDisk\versiones\<version>\.
// - Updates the desktop shortcut (creates it if missing) and the ones pinned to the
//   taskbar (if any, whatever their name). No scheduled task.
// Linux:
// - Copies alphadisk to ~/.local/share/AlphaDisk/versiones/<version>/ (XDG_DATA_HOME), with its icon.
// - Points the applications menu entry (~/.local/share/applications/alphadisk.desktop) there: the dock's
//   pinned icon uses that same file, so it follows. On the desktop folder (if there is one), the
//   "AlphaDisk <version>" launcher.
// The open AlphaDisk is not touched (it runs from another folder), so you can install with it
// open: the next time it is opened, it is the new one. Deletes nothing: earlier versions stay in their folder.
//
// Usage: node scripts/install.mjs [--desde <build folder>]   (default src-tauri/target/release)
// `npm run release` builds and then runs this.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { registerHere } from "./app-versions.mjs";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const arg = (name) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : undefined;
};
const from = path.resolve(arg("--desde") ?? path.join(repo, "src-tauri", "target", "release"));
const version = JSON.parse(fs.readFileSync(path.join(repo, "src-tauri", "tauri.conf.json"), "utf8")).version;
const windows = process.platform === "win32";
const FILES = windows ? ["alphadisk.exe"] : ["alphadisk"];

for (const f of FILES) {
  if (!fs.existsSync(path.join(from, f))) {
    console.error(`Falta ${f} en ${from}. ¿Se compiló? (npx tauri build --no-bundle)`);
    process.exit(1);
  }
}

const dataHome = process.env.XDG_DATA_HOME && path.isAbsolute(process.env.XDG_DATA_HOME) ? process.env.XDG_DATA_HOME : path.join(os.homedir(), ".local", "share");
const base = windows
  ? path.join(process.env.LOCALAPPDATA ?? path.join(process.env.USERPROFILE, "AppData", "Local"), "AlphaDisk", "versiones")
  : path.join(dataHome, "AlphaDisk", "versiones");
/** Copies to the version's folder; if that version is open (files in use), to one next to it. */
function install() {
  const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, "");
  for (const dir of [path.join(base, version), path.join(base, `${version}-${stamp}`)]) {
    try {
      fs.mkdirSync(dir, { recursive: true });
      for (const f of FILES) {
        fs.copyFileSync(path.join(from, f), path.join(dir, f));
        if (!windows) fs.chmodSync(path.join(dir, f), 0o755);
      }
      return dir;
    } catch (e) {
      // ETXTBSY: on Linux, the binary of a running version.
      if (e.code !== "EBUSY" && e.code !== "EPERM" && e.code !== "ETXTBSY") throw e;
      console.log(`${dir} está en uso (esa versión está abierta): se instala al lado.`);
    }
  }
  throw new Error("No se pudo copiar la versión nueva.");
}

const dir = install();
// app-versions: this computer's copy of the code is here (the updater rebuilds from it).
registerHere(repo);
const old = fs.existsSync(base) ? fs.readdirSync(base).filter((d) => path.join(base, d) !== dir) : [];
const done = () => {
  console.log(`\nAlphaDisk ${version} instalada en ${dir}.`);
  if (old.length) console.log(`Versiones anteriores (no se borraron): ${old.join(", ")} en ${base}`);
  console.log("La AlphaDisk que esté abierta sigue igual; la próxima vez que se abra desde el acceso directo es la nueva.");
};

if (!windows) {
  installLinux();
  done();
  process.exit(0);
}

/** Linux: menu entry (and desktop launcher) pointing to this version. */
function installLinux() {
  const exe = path.join(dir, "alphadisk");
  const icon = path.join(dir, "alphadisk.png");
  fs.copyFileSync(path.join(repo, "src-tauri", "icons", "128x128@2x.png"), icon);
  // A .desktop value: spaces and the rest go quoted in Exec (and % is doubled there).
  const execQ = `"${exe.replace(/(["`$\\])/g, "\\$1").replace(/%/g, "%%")}"`;
  const entry = (name) =>
    [
      "[Desktop Entry]",
      "Type=Application",
      `Name=${name}`,
      "GenericName=Uso del disco",
      "Comment=Búsqueda instantánea de archivos y uso del disco",
      `Exec=${execQ}`,
      `Icon=${icon}`,
      "Terminal=false",
      "Categories=Utility;System;FileTools;",
      "Keywords=disco;archivos;buscar;espacio;disk;files;search;",
      // The window's WM_CLASS: so the dock groups it with this icon.
      "StartupWMClass=Alphadisk",
      "StartupNotify=true",
      `X-AlphaDisk-Version=${version}`,
      "",
    ].join("\n");
  const apps = path.join(dataHome, "applications");
  fs.mkdirSync(apps, { recursive: true });
  const menu = path.join(apps, "alphadisk.desktop");
  const before = fs.existsSync(menu) ? (fs.readFileSync(menu, "utf8").match(/^Exec=(.*)$/m)?.[1] ?? "") : "";
  fs.writeFileSync(menu, entry("AlphaDisk"));
  console.log(`Menú de aplicaciones: ${menu}\n  antes: ${before || "(nuevo)"}\n  ahora: ${exe}`);
  try {
    execFileSync("update-desktop-database", [apps], { stdio: "ignore" });
  } catch {
    /* optional: the menu picks it up anyway */
  }

  // Desktop: an "AlphaDisk <version>" launcher (the old ones are replaced by the new one).
  let desktop = "";
  try {
    desktop = execFileSync("xdg-user-dir", ["DESKTOP"], { encoding: "utf8" }).trim();
  } catch {
    desktop = path.join(os.homedir(), "Desktop");
  }
  if (!desktop || desktop === os.homedir() || !fs.existsSync(desktop)) return;
  const name = `AlphaDisk ${version}.desktop`;
  const ours = fs.readdirSync(desktop).filter((f) => /^AlphaDisk.*\.desktop$/i.test(f) && /X-AlphaDisk-Version=/.test(fs.readFileSync(path.join(desktop, f), "utf8")));
  const replaced = ours.filter((f) => f !== name);
  for (const f of replaced) fs.rmSync(path.join(desktop, f));
  const file = path.join(desktop, name);
  fs.writeFileSync(file, entry(`AlphaDisk ${version}`), { mode: 0o755 });
  fs.chmodSync(file, 0o755);
  // GNOME's desktop only launches the ones marked as trusted.
  try {
    execFileSync("gio", ["set", file, "metadata::trusted", "true"], { stdio: "ignore" });
  } catch {
    /* other desktops don't need it */
  }
  console.log(`Escritorio: ${name}${replaced.length ? ` (reemplaza a ${replaced.join(", ")})` : ""}`);
}

const exe = path.join(dir, "alphadisk.exe");

// Shortcuts: through inline PowerShell (WScript.Shell), which works even if .ps1 files are blocked.
const ps = (script) => execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], { encoding: "utf8" }).trim();
const q = (s) => `'${s.replace(/'/g, "''")}'`;
/** Points a shortcut (new or existing) to the installed version. Returns where it pointed. */
const point = (file) =>
  ps(
    [
      `$sh = New-Object -ComObject WScript.Shell`,
      `$l = $sh.CreateShortcut(${q(file)})`,
      `$antes = $l.TargetPath`,
      `$l.TargetPath = ${q(exe)}`,
      `$l.IconLocation = ${q(`${exe},0`)}`,
      `$l.Description = ${q(`AlphaDisk ${version}`)}`,
      `if (-not $l.WorkingDirectory) { $l.WorkingDirectory = $env:USERPROFILE }`,
      `$l.Save()`,
      `$antes`,
    ].join("; "),
  );
const targetOf = (file) => ps(`(New-Object -ComObject WScript.Shell).CreateShortcut(${q(file)}).TargetPath`);

// Desktop: an "AlphaDisk <version>" shortcut. If there was already an AlphaDisk one (any
// version), it is pointed to the new one and renamed; otherwise, it is created.
const desktop = ps("[Environment]::GetFolderPath('Desktop')");
const name = `AlphaDisk ${version}.lnk`;
const ours = fs
  .readdirSync(desktop)
  .filter((f) => /^AlphaDisk.*\.lnk$/i.test(f))
  .filter((f) => /alphadisk\.exe$/i.test(targetOf(path.join(desktop, f))));
const main = ours.find((f) => f.toLowerCase() === name.toLowerCase()) ?? ours[0] ?? name;
const before = point(path.join(desktop, main));
if (main !== name) fs.renameSync(path.join(desktop, main), path.join(desktop, name));
console.log(`Escritorio: ${name}${main !== name ? ` (antes "${main}")` : ""}\n  antes: ${before || "(nuevo)"}\n  ahora: ${exe}`);
// Other old AlphaDisk shortcuts on the desktop: also to the new version.
for (const f of ours.filter((f) => f !== main)) {
  point(path.join(desktop, f));
  console.log(`También actualizado: ${f}`);
}

// Pinned to the taskbar (if present): every AlphaDisk shortcut there, whatever its name. Pinning the desktop
// shortcut keeps its version in the name («AlphaDisk 0.2.1.lnk»), not only «AlphaDisk.lnk». Each one is pointed to
// the new version but keeps its name: the taskbar finds its pins by file, and a renamed one could be lost.
const taskbar = path.join(process.env.APPDATA ?? "", "Microsoft", "Internet Explorer", "Quick Launch", "User Pinned", "TaskBar");
const pins = fs.existsSync(taskbar)
  ? fs
      .readdirSync(taskbar)
      .filter((f) => /^AlphaDisk.*\.lnk$/i.test(f))
      .filter((f) => /alphadisk\.exe$/i.test(targetOf(path.join(taskbar, f))))
  : [];
for (const f of pins) {
  const was = point(path.join(taskbar, f));
  console.log(`Barra de tareas: ${f}\n  antes: ${was}\n  ahora: ${exe}`);
}

done();
