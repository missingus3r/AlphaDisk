// Tests of measure-lib.mjs, over a fake /proc in a temporary folder (and real processes for killTree).
//   node --test scripts/measure-lib.test.mjs
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { cpuTicks, gpuMem, killTree, mappedLibs, median, processTree, pssKb, rssKb, startTime, summarize } from "./measure-lib.mjs";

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

test("gpuMem counts each drm client once, with its shared and resident parts, in kB", () => {
  const client =
    "drm-driver:\ti915\ndrm-client-id:\t7\ndrm-total-system0:\t2 MiB\ndrm-total-stolen-system0:\t512 KiB\n" +
    "drm-shared-system0:\t1 MiB\ndrm-shared-stolen-system0:\t0\ndrm-resident-system0:\t1536 KiB\n";
  const proc = fakeProc({
    10: { ppid: 1, fdinfo: { 3: client, 4: client, 5: "pos:\t0\nflags:\t02\n" } },
    11: { ppid: 10, fdinfo: { 6: "drm-client-id:\t8\ndrm-memory-system:\t1024\n" } },
  });
  try {
    const seen = new Set();
    assert.deepEqual(gpuMem(10, proc, seen), { total: 2048 + 512, shared: 1024, resident: 1536 }, "two fds of the same client: once");
    assert.deepEqual(gpuMem(10, proc, seen), { total: 0, shared: 0, resident: 0 }, "already counted in this sample");
    assert.deepEqual(gpuMem(11, proc, new Set()), { total: 1, shared: 0, resident: 0 }, "drm-memory-* when there is no drm-total-*; plain bytes");
  } finally {
    rmSync(proc, { recursive: true });
  }
});

test("mappedLibs lists the shared libraries a process has mapped, also the ones loaded with dlopen", () => {
  const proc = fakeProc({ 10: { ppid: 1 } });
  writeFileSync(
    join(proc, "10", "maps"),
    [
      "5600-5700 r-xp 00000000 08:01 1 /opt/app/alphadisk-gpui",
      "7f00-7f10 r-xp 00000000 08:01 2 /usr/lib/x86_64-linux-gnu/libvulkan_intel.so",
      "7f10-7f20 r--p 00000000 08:01 2 /usr/lib/x86_64-linux-gnu/libvulkan_intel.so",
      "7f20-7f30 r-xp 00000000 08:01 3 /usr/lib/x86_64-linux-gnu/libvulkan.so.1.4.0",
      "7f30-7f40 rw-s 00000000 00:01 4 /memfd:wayland-shm (deleted)",
      "7f40-7f50 r--p 00000000 08:01 5 /usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
      "7ff0-7fff rw-p 00000000 00:00 0 [stack]",
    ].join("\n") + "\n",
  );
  try {
    assert.deepEqual([...mappedLibs(10, proc)].sort(), ["/usr/lib/x86_64-linux-gnu/libvulkan.so.1.4.0", "/usr/lib/x86_64-linux-gnu/libvulkan_intel.so"]);
    assert.equal(mappedLibs(99, proc).size, 0, "a process that is gone maps nothing");
  } finally {
    rmSync(proc, { recursive: true });
  }
});

test("startTime is field 22 of stat (a reused PID has another one)", () => {
  const proc = fakeProc({ 10: { ppid: 1, stat: "10 (a b) S 1 0 0 0 0 0 0 0 0 0 150 50 0 0 20 0 1 0 987654 0 0" } });
  try {
    assert.equal(startTime(10, proc), 987654);
    assert.equal(startTime(99, proc), null);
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

test("summarize gives the total with and without the shared GPU memory, and the CPU share of the phase", () => {
  const samples = [
    { t: 0, pss: 100, gpu: 10, gpuShared: 4, gpuResident: 8, rss: 150, ticks: 0 },
    { t: 1000, pss: 200, gpu: 30, gpuShared: 10, gpuResident: 20, rss: 250, ticks: 50 },
    { t: 2000, pss: 300, gpu: 20, gpuShared: 10, gpuResident: 14, rss: 350, ticks: 100 },
  ];
  const s = summarize(samples, 100);
  assert.equal(s.pss, 200);
  assert.equal(s.gpu, 20);
  assert.equal(s.gpuPrivate, 12, "total minus shared");
  assert.equal(s.gpuResident, 14);
  assert.equal(s.total, 220, "PSS + all the GPU memory (upper bound)");
  assert.equal(s.totalLow, 212, "PSS + the private GPU memory (lower bound)");
  assert.equal(s.totalMax, 320);
  assert.equal(s.rss, 250);
  assert.equal(s.cpuPct, 50, "100 ticks at 100/s over 2 s");
});

test("killTree also ends children left behind when their parent already died", async () => {
  const sh = spawn("sh", ["-c", "sleep 100 & sleep 100 & wait"], { stdio: "ignore" });
  await new Promise((r) => setTimeout(r, 300));
  const known = new Map(processTree(sh.pid).map((pid) => [pid, startTime(pid)]));
  assert.ok(known.size >= 3);
  process.kill(sh.pid, "SIGKILL");
  await new Promise((r) => setTimeout(r, 200));
  await killTree(sh.pid, 500, known);
  const alive = [...known.keys()].filter((pid) => {
    try {
      process.kill(pid, 0);
      return true;
    } catch {
      return false;
    }
  });
  assert.deepEqual(alive, [], "the orphaned sleeps are gone too");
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
