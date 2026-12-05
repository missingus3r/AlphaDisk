#!/usr/bin/env node
// Measures AlphaDisk with Tauri against AlphaDisk with GPUI (branch `gpui`, Linux): RAM (PSS of the whole process
// tree, plus the GPU memory of its DRM clients), CPU and release size. Design: docs/es/specs/2026-12-04-alphadisk-gpui-design.md.
//
//   node scripts/measure-gpui.mjs [--runs 3]
//
// Before: build both release binaries of this branch (`npx tauri build --no-bundle` and `cargo build --release` in
// gpui-app/) and close any AlphaDisk (the Tauri one would only bring the open one to the front).
// Each run starts each app on a fresh copy of ~/.local/share/AlphaDisk (settings + saved index, never the real
// folder), waits until every volume is walked, and samples once a second:
//   rest 60 s → search (scripts/measure-queries.txt, one every 2 s, typed by the app) → after 30 s.
// The installed 0.2.3 is measured at rest only (it has no --measure-queries): the control that the feature split did
// not change the Tauri app. Results: /tmp/alphadisk-measure/results.json and a Markdown table on stdout.
import { spawn, execFileSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, mkdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cpuTicks, gpuKb, killTree, median, processTree, pssKb, rssKb, summarize } from "./measure-lib.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const OUT = "/tmp/alphadisk-measure";
const REAL_DATA = join(process.env.XDG_DATA_HOME || join(homedir(), ".local", "share"), "AlphaDisk");
const QUERIES = join(root, "scripts", "measure-queries.txt");
const REST_S = 60;
const AFTER_S = 30;
const SETTLE_S = 5;
const READY_TIMEOUT_S = 180;
const CLK_TCK = Number(execFileSync("getconf", ["CLK_TCK"], { encoding: "utf8" }).trim()) || 100;

const runsArg = process.argv.indexOf("--runs");
const RUNS = runsArg > 0 ? Number(process.argv[runsArg + 1]) : 3;

const APPS = [
  { id: "tauri", label: "Tauri (rama)", bin: join(OUT, "bin", "tauri", "alphadisk"), src: join(root, "src-tauri", "target", "release", "alphadisk"), search: true },
  { id: "gpui", label: "GPUI", bin: join(root, "gpui-app", "target", "release", "alphadisk-gpui"), search: true },
  { id: "tauri-0.2.3", label: "Tauri 0.2.3 instalada", bin: join(REAL_DATA, "versiones", "0.2.3", "alphadisk"), search: false },
];

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.error(new Date().toISOString().slice(11, 19), ...a);

function preflight() {
  // The Tauri app is single instance: an open AlphaDisk would swallow the measured one.
  const open = execFileSync("sh", ["-c", "pgrep -x alphadisk || true"], { encoding: "utf8" }).trim();
  if (open) throw new Error(`Cerrá AlphaDisk antes de medir (PID ${open.split("\n").join(", ")}).`);
  for (const a of APPS) {
    const file = a.src ?? a.bin;
    if (!existsSync(file)) throw new Error(`Falta ${file}: compilalo antes.`);
  }
  if (!existsSync(join(REAL_DATA, "settings.json"))) throw new Error(`No hay ${REAL_DATA}/settings.json: abrí AlphaDisk una vez.`);
  rmSync(OUT, { recursive: true, force: true });
  mkdirSync(join(OUT, "bin", "tauri"), { recursive: true });
  // A copy, so a rebuild in the middle of the runs does not change what is measured.
  copyFileSync(APPS[0].src, APPS[0].bin);
  execFileSync("chmod", ["+x", APPS[0].bin]);
}

/** A fresh data folder: the real settings and saved index, nothing of the webview. */
function freshData(name) {
  const dir = join(OUT, "data", name);
  mkdirSync(dir, { recursive: true });
  copyFileSync(join(REAL_DATA, "settings.json"), join(dir, "settings.json"));
  if (existsSync(join(REAL_DATA, "index"))) cpSync(join(REAL_DATA, "index"), join(dir, "index"), { recursive: true });
  return dir;
}

/** Every volume of the settings walked (the bench gets an `index <vol> walk` line per volume). */
async function waitWalked(bench, volumes) {
  const until = Date.now() + READY_TIMEOUT_S * 1000;
  while (Date.now() < until) {
    const text = existsSync(bench) ? readFileSync(bench, "utf8") : "";
    const done = volumes.filter((v) => text.includes(`"event":"index ${v} walk"`) || text.includes(`"event":"index ${v} mft"`));
    if (done.length === volumes.length) return;
    await sleep(500);
  }
  throw new Error(`los volúmenes no terminaron de indexarse en ${READY_TIMEOUT_S} s`);
}

function sample(pid, t0) {
  const tree = processTree(pid);
  const seen = new Set();
  let pss = 0;
  let rss = 0;
  let gpu = 0;
  let ticks = 0;
  for (const p of tree) {
    pss += pssKb(p);
    rss += rssKb(p);
    gpu += gpuKb(p, "/proc", seen);
    ticks += cpuTicks(p);
  }
  return { t: Date.now() - t0, pss, rss, gpu, ticks, procs: tree.length };
}

async function phase(pid, t0, seconds) {
  const samples = [];
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    samples.push(sample(pid, t0));
    await sleep(1000);
  }
  samples.push(sample(pid, t0));
  return { ...summarize(samples, CLK_TCK), procs: Math.max(...samples.map((s) => s.procs)) };
}

async function measure(app, run) {
  const name = `${app.id}-${run}`;
  const data = freshData(name);
  const bench = join(data, "bench.jsonl");
  const qfile = join(data, "queries.txt");
  const empty = join(OUT, "no-app-versions");
  mkdirSync(empty, { recursive: true });
  const args = ["--bench", bench];
  if (app.search) args.push("--measure-queries", qfile);
  const settings = JSON.parse(readFileSync(join(data, "settings.json"), "utf8"));
  const child = spawn(app.bin, args, { env: { ...process.env, ALPHADISK_DATA_DIR: data, APP_VERSIONS_HOME: empty }, stdio: "ignore" });
  let exited = false;
  child.on("exit", () => (exited = true));
  const t0 = Date.now();
  try {
    await waitWalked(bench, settings.volumes);
    await sleep(SETTLE_S * 1000);
    if (exited) throw new Error("la app se cerró sola");
    log(`${name}: reposo ${REST_S} s`);
    const result = { app: app.id, run, rest: await phase(child.pid, t0, REST_S) };
    if (app.search) {
      const queries = readFileSync(QUERIES, "utf8").split("\n").filter((l) => l.trim());
      log(`${name}: ${queries.length} búsquedas`);
      writeFileSync(qfile, queries.join("\n") + "\n");
      // Each query 2 s, then the box is emptied (2 s more), plus the poll of the file.
      result.search = await phase(child.pid, t0, queries.length * 2 + 3);
      log(`${name}: después ${AFTER_S} s`);
      result.after = await phase(child.pid, t0, AFTER_S);
    }
    if (exited) throw new Error("la app se cerró durante la medición");
    return result;
  } catch (e) {
    log(`${name}: FALLÓ: ${e.message}`);
    return { app: app.id, run, failed: e.message };
  } finally {
    await killTree(child.pid);
  }
}

/** The binary and the shared libraries one app loads and the other does not (`ldd`), in bytes. */
function sizes() {
  const libs = (bin) => {
    const out = execFileSync("ldd", [bin], { encoding: "utf8" });
    const map = new Map();
    for (const m of out.matchAll(/^\s*(\S+) => (\/\S+)/gm)) map.set(m[1], realpathSync(m[2]));
    return map;
  };
  const [t, g] = [libs(APPS[0].bin), libs(APPS[1].bin)];
  const own = (a, b) => [...a].filter(([name]) => !b.has(name)).map(([name, path]) => ({ name, bytes: statSync(path).size }));
  const sum = (xs) => xs.reduce((s, x) => s + x.bytes, 0);
  const tOwn = own(t, g);
  const gOwn = own(g, t);
  return {
    tauri: { binary: statSync(APPS[0].bin).size, libs: t.size, ownLibs: tOwn.length, ownLibBytes: sum(tOwn), biggest: tOwn.sort((a, b) => b.bytes - a.bytes).slice(0, 8) },
    gpui: { binary: statSync(APPS[1].bin).size, libs: g.size, ownLibs: gOwn.length, ownLibBytes: sum(gOwn), biggest: gOwn.sort((a, b) => b.bytes - a.bytes).slice(0, 8) },
  };
}

const mb = (kb) => (kb / 1024).toFixed(1);

function table(results) {
  const lines = ["| App | Fase | Total (PSS+GPU) MB | PSS MB | GPU MB | RSS MB | CPU % | Procesos |", "|---|---|---|---|---|---|---|---|"];
  for (const app of APPS) {
    for (const ph of ["rest", "search", "after"]) {
      const rs = results.filter((r) => r.app === app.id && r[ph]).map((r) => r[ph]);
      if (!rs.length) continue;
      const f = (key, fmt) => {
        const xs = rs.map((r) => r[key]);
        return `${fmt(median(xs))} (${fmt(Math.min(...xs))}–${fmt(Math.max(...xs))})`;
      };
      lines.push(`| ${app.label} | ${{ rest: "reposo", search: "buscando", after: "después" }[ph]} | ${f("total", mb)} | ${f("pss", mb)} | ${f("gpu", mb)} | ${f("rss", mb)} | ${f("cpuPct", (x) => x.toFixed(1))} | ${Math.max(...rs.map((r) => r.procs))} |`);
    }
  }
  return lines.join("\n");
}

preflight();
const results = [];
for (let run = 1; run <= RUNS; run++) {
  // The order turns every run, so a slow drift of the machine does not always fall on the same app.
  const order = APPS.map((_, i) => APPS[(i + run - 1) % APPS.length]);
  for (const app of order) {
    log(`corrida ${run}/${RUNS}: ${app.label}`);
    results.push(await measure(app, run));
    writeFileSync(join(OUT, "results.json"), JSON.stringify({ results }, null, 2));
  }
}
const sz = sizes();
writeFileSync(join(OUT, "results.json"), JSON.stringify({ results, sizes: sz, clkTck: CLK_TCK, runs: RUNS }, null, 2));
console.log(table(results));
console.log();
console.log(`Ejecutable: Tauri ${(sz.tauri.binary / 1048576).toFixed(1)} MB, GPUI ${(sz.gpui.binary / 1048576).toFixed(1)} MB.`);
console.log(`Bibliotecas que solo carga Tauri: ${sz.tauri.ownLibs} (${(sz.tauri.ownLibBytes / 1048576).toFixed(1)} MB); solo GPUI: ${sz.gpui.ownLibs} (${(sz.gpui.ownLibBytes / 1048576).toFixed(1)} MB).`);
const failed = results.filter((r) => r.failed);
if (failed.length) console.log(`Corridas fallidas: ${failed.map((r) => `${r.app}-${r.run} (${r.failed})`).join(", ")}`);
