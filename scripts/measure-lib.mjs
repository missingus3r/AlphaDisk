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
 * GPU memory of the process's DRM clients, in kB: the `drm-total-*` keys of /proc/<pid>/fdinfo (or `drm-memory-*`
 * on drivers without them). A client open in several fds or processes counts once per `seen` (one per sample).
 */
export function gpuKb(pid, proc = "/proc", seen = new Set()) {
  const dir = join(proc, String(pid), "fdinfo");
  let fds = [];
  try {
    fds = readdirSync(dir);
  } catch {
    return 0;
  }
  let kb = 0;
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
    kb += /^drm-total-/m.test(text) ? sum("drm-total") : sum("drm-memory");
  }
  return Math.round(kb);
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
 * One phase: samples `{ t (ms), pss, gpu, rss (kB), ticks }` of the whole tree. Means of the memory, the largest
 * total, and the CPU used over the phase as a share of one core.
 */
export function summarize(samples, clkTck = 100) {
  const first = samples[0];
  const last = samples[samples.length - 1];
  const secs = (last.t - first.t) / 1000;
  return {
    pss: mean(samples.map((s) => s.pss)),
    gpu: mean(samples.map((s) => s.gpu)),
    rss: mean(samples.map((s) => s.rss)),
    total: mean(samples.map((s) => s.pss + s.gpu)),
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

/** SIGTERM to the root (the app saves and closes), then SIGKILL to whatever of its tree is left after `graceMs`. */
export async function killTree(rootPid, graceMs = 5000) {
  const tree = processTree(rootPid);
  try {
    process.kill(rootPid, "SIGTERM");
  } catch {
    // Already gone.
  }
  const until = Date.now() + graceMs;
  while (Date.now() < until && tree.some(alive)) await new Promise((r) => setTimeout(r, 100));
  for (const pid of [...tree, ...processTree(rootPid)]) {
    try {
      process.kill(pid, "SIGKILL");
    } catch {
      // Already gone.
    }
  }
  while (tree.some(alive)) await new Promise((r) => setTimeout(r, 50));
}
