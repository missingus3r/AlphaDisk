// What scripts/measure-gpui.mjs reads from /proc (Linux): the process tree of an app, its memory (PSS, RSS and the
// GPU memory its DRM clients hold) and its CPU time; and how to end a whole tree. `proc` is only for the tests.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const read = (file) => {
  try {
    return readFileSync(file, "utf8");
  } catch {
    return "";
  }
};

/** `rootPid` and every process under it (children, grandchildren…), by the `PPid` of /proc/<pid>/status. */
export function processTree(rootPid, proc = "/proc") {
  const parent = new Map();
  for (const name of readdirSync(proc)) {
    if (!/^\d+$/.test(name)) continue;
    const m = /^PPid:\s*(\d+)/m.exec(read(join(proc, name, "status")));
    if (m) parent.set(Number(name), Number(m[1]));
  }
  const tree = [rootPid];
  for (let i = 0; i < tree.length; i++) for (const [pid, ppid] of parent) if (ppid === tree[i]) tree.push(pid);
  return tree;
}

const kbLine = (text, key) => Number(new RegExp(`^${key}:\\s*(\\d+)\\s*kB`, "m").exec(text)?.[1] ?? 0);

/** Proportional set size: shared pages split among the processes that map them. 0 when the process is gone. */
export const pssKb = (pid, proc = "/proc") => kbLine(read(join(proc, String(pid), "smaps_rollup")), "Pss");

export const rssKb = (pid, proc = "/proc") => kbLine(read(join(proc, String(pid), "status")), "VmRSS");

const UNIT_KB = { "": 1 / 1024, KiB: 1, MiB: 1024, GiB: 1024 * 1024 };

/**
 * GPU memory of the process's DRM clients, in kB, from /proc/<pid>/fdinfo: `total` (the `drm-total-*` keys, or
 * `drm-memory-*` on drivers without them), the part of it `shared` with other clients (`drm-shared-*`: WebKit's web
 * process renders into buffers its UI process imports, so the same buffers show in both) and the part `resident`
 * in memory (`drm-resident-*`). A client open in several fds or processes counts once per `seen` (one per sample).
 */
export function gpuMem(pid, proc = "/proc", seen = new Set()) {
  const out = { total: 0, shared: 0, resident: 0 };
  const dir = join(proc, String(pid), "fdinfo");
  let fds = [];
  try {
    fds = readdirSync(dir);
  } catch {
    return out;
  }
  for (const fd of fds) {
    const text = read(join(dir, fd));
    const id = /^drm-client-id:\s*(\d+)/m.exec(text)?.[1];
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const sum = (prefix) => {
      let s = 0;
      for (const m of text.matchAll(new RegExp(`^${prefix}-[^:]+:\\s*(\\d+)\\s*(KiB|MiB|GiB)?`, "gm"))) s += Number(m[1]) * UNIT_KB[m[2] ?? ""];
      return s;
    };
    out.total += /^drm-total-/m.test(text) ? sum("drm-total") : sum("drm-memory");
    out.shared += sum("drm-shared");
    out.resident += sum("drm-resident");
  }
  for (const k of Object.keys(out)) out[k] = Math.round(out[k]);
  return out;
}

/** The shared libraries (`.so` files) mapped by the process, also the ones loaded at run time with dlopen. */
export function mappedLibs(pid, proc = "/proc") {
  const libs = new Set();
  for (const line of read(join(proc, String(pid), "maps")).split("\n")) {
    const path = line.split(/\s+/).slice(5).join(" ");
    if (path.startsWith("/") && /\.so(\.[\d.]+)?$/.test(path)) libs.add(path);
  }
  return libs;
}

/** Field 22 of /proc/<pid>/stat (start time in ticks since boot): a PID reused by another process has another one. */
export function startTime(pid, proc = "/proc") {
  const text = read(join(proc, String(pid), "stat"));
  if (!text) return null;
  const v = Number(text.slice(text.lastIndexOf(")") + 2).split(" ")[19]);
  return Number.isFinite(v) ? v : null;
}

/** utime + stime of /proc/<pid>/stat, in clock ticks (the name can hold spaces and parentheses). */
export function cpuTicks(pid, proc = "/proc") {
  const text = read(join(proc, String(pid), "stat"));
  const rest = text.slice(text.lastIndexOf(")") + 2).split(" ");
  // `rest[0]` is field 3 (state): utime is field 14, stime field 15.
  return (Number(rest[11]) || 0) + (Number(rest[12]) || 0);
}

export function median(xs) {
  const s = [...xs].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
}

const mean = (xs) => xs.reduce((a, b) => a + b, 0) / Math.max(1, xs.length);

/**
 * One phase: samples `{ t (ms), pss, gpu, gpuShared, gpuResident, rss (kB), ticks }` of the whole tree. Means of the
 * memory, with the total as a range: `total` = PSS + all the GPU memory (upper bound), `totalLow` = PSS + the GPU
 * memory not shared between clients (lower bound); the largest total, and the CPU used over the phase as a share of
 * one core.
 */
export function summarize(samples, clkTck = 100) {
  const first = samples[0];
  const last = samples[samples.length - 1];
  const secs = (last.t - first.t) / 1000;
  return {
    pss: mean(samples.map((s) => s.pss)),
    gpu: mean(samples.map((s) => s.gpu)),
    gpuPrivate: mean(samples.map((s) => s.gpu - (s.gpuShared ?? 0))),
    gpuResident: mean(samples.map((s) => s.gpuResident ?? 0)),
    rss: mean(samples.map((s) => s.rss)),
    total: mean(samples.map((s) => s.pss + s.gpu)),
    totalLow: mean(samples.map((s) => s.pss + s.gpu - (s.gpuShared ?? 0))),
    totalMax: Math.max(...samples.map((s) => s.pss + s.gpu)),
    cpuPct: secs > 0 ? ((last.ticks - first.ticks) / clkTck / secs) * 100 : 0,
  };
}

const alive = (pid) => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

/**
 * SIGTERM to the root (the app saves and closes), then SIGKILL to whatever is left after `graceMs`: its tree now and
 * every process `known` saw in it (pid → start time; children of a root that already died are no longer under it).
 * A PID whose start time changed belongs to another process now and is left alone. Waits at most `graceMs` more.
 */
export async function killTree(rootPid, graceMs = 5000, known = new Map()) {
  const targets = new Map(known);
  for (const pid of processTree(rootPid)) if (!targets.has(pid)) targets.set(pid, startTime(pid));
  const ours = () => [...targets].filter(([pid, start]) => alive(pid) && (start === null || startTime(pid) === start)).map(([pid]) => pid);
  try {
    process.kill(rootPid, "SIGTERM");
  } catch {
    // Already gone.
  }
  let until = Date.now() + graceMs;
  while (Date.now() < until && ours().length) await new Promise((r) => setTimeout(r, 100));
  for (const pid of processTree(rootPid)) if (!targets.has(pid)) targets.set(pid, startTime(pid));
  for (const pid of ours()) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {
      // Already gone.
    }
  }
  until = Date.now() + graceMs;
  while (Date.now() < until && ours().length) await new Promise((r) => setTimeout(r, 50));
}
