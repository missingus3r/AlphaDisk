// Tests of measure-lib.mjs, over a fake /proc in a temporary folder (and real processes for killTree).
//   node --test scripts/measure-lib.test.mjs
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { cpuTicks, gpuKb, killTree, median, processTree, pssKb, rssKb, summarize } from "./measure-lib.mjs";

/** A fake /proc: `procs` is { pid: { ppid, pss, rss, stat, fdinfo: { fd: text } } }. */
function fakeProc(procs) {
  const root = mkdtempSync(join(tmpdir(), "measure-proc-"));
  for (const [pid, p] of Object.entries(procs)) {
    const dir = join(root, pid);
    mkdirSync(join(dir, "fdinfo"), { recursive: true });
    writeFileSync(join(dir, "status"), `Name:\tx\nPPid:\t${p.ppid}\nVmRSS:\t${p.rss ?? 0} kB\n`);
    writeFileSync(join(dir, "smaps_rollup"), `00400000-7fff [rollup]\nRss:  ${p.rss ?? 0} kB\nPss:  ${p.pss ?? 0} kB\n`);
    writeFileSync(join(dir, "stat"), p.stat ?? `${pid} (x) S ${p.ppid} 0 0 0 0 0 0 0 0 0 0 0 0 0 0`);
    for (const [fd, text] of Object.entries(p.fdinfo ?? {})) writeFileSync(join(dir, "fdinfo", fd), text);
  }
  // Entries that are not processes are ignored.
  writeFileSync(join(root, "meminfo"), "MemTotal: 1 kB\n");
  return root;
}

test("processTree finds the grandchildren (like WebKitWebProcess)", () => {
  const proc = fakeProc({ 10: { ppid: 1 }, 11: { ppid: 10 }, 12: { ppid: 11 }, 20: { ppid: 1 } });
  try {
    assert.deepEqual(processTree(10, proc).sort(), [10, 11, 12]);
  } finally {
    rmSync(proc, { recursive: true });
  }
});

test("pss and rss in kB", () => {
  const proc = fakeProc({ 10: { ppid: 1, pss: 1234, rss: 2000 } });
  try {
    assert.equal(pssKb(10, proc), 1234);
    assert.equal(rssKb(10, proc), 2000);
    assert.equal(pssKb(99, proc), 0, "a process that is gone counts 0");
  } finally {
    rmSync(proc, { recursive: true });
  }
});

test("gpuKb counts each drm client once, in kB", () => {
  const client = "drm-driver:\ti915\ndrm-client-id:\t7\ndrm-total-system0:\t2 MiB\ndrm-total-stolen-system0:\t512 KiB\n";
  const proc = fakeProc({
    10: { ppid: 1, fdinfo: { 3: client, 4: client, 5: "pos:\t0\nflags:\t02\n" } },
    11: { ppid: 10, fdinfo: { 6: "drm-client-id:\t8\ndrm-memory-system:\t1024\n" } },
  });
  try {
    const seen = new Set();
    assert.equal(gpuKb(10, proc, seen), 2048 + 512, "two fds of the same client: once");
    assert.equal(gpuKb(10, proc, seen), 0, "already counted in this sample");
    assert.equal(gpuKb(11, proc, new Set()), 1, "drm-memory-* when there is no drm-total-*; plain bytes");
  } finally {
    rmSync(proc, { recursive: true });
  }
});

test("cpuTicks is utime + stime, even with spaces in the name", () => {
  const proc = fakeProc({ 10: { ppid: 1, stat: "10 (Web Content) S 1 0 0 0 0 0 0 0 0 0 150 50 0 0" } });
  try {
    assert.equal(cpuTicks(10, proc), 200);
  } finally {
    rmSync(proc, { recursive: true });
  }
});

test("median", () => {
  assert.equal(median([3, 1, 2]), 2);
  assert.equal(median([4, 1, 3, 2]), 2.5);
});

test("summarize gives total = pss + gpu and the CPU share of the phase", () => {
  const samples = [
    { t: 0, pss: 100, gpu: 10, rss: 150, ticks: 0 },
    { t: 1000, pss: 200, gpu: 30, rss: 250, ticks: 50 },
    { t: 2000, pss: 300, gpu: 20, rss: 350, ticks: 100 },
  ];
  const s = summarize(samples, 100);
  assert.equal(s.pss, 200);
  assert.equal(s.gpu, 20);
  assert.equal(s.total, 220);
  assert.equal(s.totalMax, 320);
  assert.equal(s.rss, 250);
  assert.equal(s.cpuPct, 50, "100 ticks at 100/s over 2 s");
});

test("killTree leaves the process and its children dead", async () => {
  const sh = spawn("sh", ["-c", "sleep 100 & sleep 100 & wait"], { stdio: "ignore" });
  await new Promise((r) => setTimeout(r, 300));
  const tree = processTree(sh.pid);
  assert.ok(tree.length >= 3, `sh and its two sleeps: ${tree}`);
  await killTree(sh.pid, 1000);
  const alive = tree.filter((pid) => {
    try {
      process.kill(pid, 0);
      return true;
    } catch {
      return false;
    }
  });
  assert.deepEqual(alive, []);
});
