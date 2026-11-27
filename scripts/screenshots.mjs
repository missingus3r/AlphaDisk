// Regenerates docs/screenshots/*.png from demo.html (the real frontend, Tauri IPC mocked, invented data).
//   node scripts/screenshots.mjs
// Starts its own Vite on port 1431 (1430 is the app's dev port) and a headless browser with a throwaway profile,
// and stops only the processes it started.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
// Optional first argument: another folder (to look at a change without touching the README images).
const out = process.argv[2] ? resolve(process.argv[2]) : join(root, "docs", "screenshots");
const PORT = 1431;
const BROWSERS = [
  "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
  "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
];
const browser = BROWSERS.find(existsSync);
if (!browser) throw new Error("no Edge or Chrome found");

const e = encodeURIComponent;
const HERO = "tipo:video tamaño:>500mb fecha:año";
const SHOTS = [
  ["home", "tab=search"],
  ["main", `tab=search&q=${e(HERO)}`],
  ["large", "tab=large"],
  ["folders", `tab=folders&folder=${e("C:\\Users\\usuario")}`],
  ["types", `tab=types&click=${e(".type-row@Modelos IA")}`],
  ["projects", `tab=projects&click=${e(".row.proj@modelo-prediccion;.row.proj@api-pagos")}`],
  ["cleanup", `tab=cleanup&click=${e(".cl-head@Descargas viejas")}`],
  ["apps", "tab=apps"],
  ["map", "tab=map"],
];

mkdirSync(out, { recursive: true });
const vite = spawn(process.execPath, [join(root, "node_modules", "vite", "bin", "vite.js"), "--port", String(PORT), "--strictPort"], { cwd: root, stdio: "ignore" });
const profile = mkdtempSync(join(tmpdir(), "alphadisk-shots-"));
try {
  let up = false;
  for (let i = 0; i < 120 && !up; i++) {
    try {
      up = (await fetch(`http://localhost:${PORT}/demo.html`)).ok;
    } catch {
      await new Promise((r) => setTimeout(r, 500));
    }
  }
  if (!up) throw new Error("Vite did not start");
  for (const [name, query] of SHOTS) {
    const file = join(out, `${name}.png`);
    const r = spawnSync(
      browser,
      [
        "--headless=new", `--screenshot=${file}`, "--window-size=1200,780", "--hide-scrollbars", "--force-device-scale-factor=1", "--virtual-time-budget=9000",
        "--disable-gpu", "--no-first-run", `--user-data-dir=${profile}`, `http://localhost:${PORT}/demo.html?${query}`,
      ],
      { stdio: "ignore", timeout: 60000 },
    );
    console.log(name, r.status === 0 && existsSync(file) ? "ok" : `failed (${r.status})`);
  }
} finally {
  vite.kill();
  rmSync(profile, { recursive: true, force: true });
}
