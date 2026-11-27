import { describe, expect, test } from "vitest";
import { diskCards, freeLevel, freePercent } from "./disks";
import type { VolumeInfo, VolumeStatus } from "./model";

const GB = 1024 ** 3;

const info = (letter: string, capacity: number, free: number, extra: Partial<VolumeInfo> = {}): VolumeInfo => ({
  letter,
  label: "",
  fs: "NTFS",
  capacity,
  free,
  cloud: false,
  selected: true,
  ...extra,
});

const status = (letter: string, capacity: number, free: number): VolumeStatus => ({
  letter,
  mode: "mft",
  phase: "ready",
  files: 0,
  bytes: 0,
  byCat: [],
  capacity,
  free,
  upToDate: true,
  stale: false,
  error: null,
});

describe("freeLevel", () => {
  test("green from 25 % free", () => {
    expect(freeLevel(25, 100)).toBe("ok");
    expect(freeLevel(24.9, 100)).toBe("warn");
  });

  test("amber from 10 % to under 25 %, red under 10 %", () => {
    expect(freeLevel(10, 100)).toBe("warn");
    expect(freeLevel(9.9, 100)).toBe("low");
    expect(freeLevel(0, 100)).toBe("low");
  });

  test("a disk without capacity is red, not a division by zero", () => {
    expect(freeLevel(0, 0)).toBe("low");
  });
});

test("freePercent rounds down, so the number never contradicts the color", () => {
  expect(freePercent(249, 1000)).toBe(24);
  expect(freePercent(99, 1000)).toBe(9);
  expect(freePercent(1000, 1000)).toBe(100);
  expect(freePercent(5, 0)).toBe(0);
});

describe("diskCards", () => {
  test("«Todos» first, the sum of the local disks without Drive", () => {
    const cards = diskCards(
      [info("C:", 900 * GB, 300 * GB), info("D:", 1000 * GB, 100 * GB, { selected: false }), info("G:", 15 * GB, 4 * GB, { cloud: true })],
      { "C:": status("C:", 900 * GB, 300 * GB), "G:": status("G:", 15 * GB, 4 * GB) },
    );
    expect(cards.map((c) => c.letter)).toEqual([null, "C:", "D:"]);
    expect(cards[0]).toMatchObject({ capacity: 1900 * GB, free: 400 * GB, used: 1500 * GB });
    expect(cards[1]).toMatchObject({ capacity: 900 * GB, free: 300 * GB, used: 600 * GB, indexed: true });
    expect(cards[2].indexed).toBe(false);
  });

  test("a single local disk has no «Todos» (it would repeat the same numbers)", () => {
    const cards = diskCards([info("C:", 900 * GB, 300 * GB), info("G:", 15 * GB, 4 * GB, { cloud: true })], {});
    expect(cards.map((c) => c.letter)).toEqual(["C:"]);
  });

  test("a disk with no capacity (an empty card reader) is left out", () => {
    const cards = diskCards([info("C:", 900 * GB, 300 * GB), info("E:", 0, 0)], {});
    expect(cards.map((c) => c.letter)).toEqual(["C:"]);
  });

  test("the indexed disk's status, which is newer, wins over the volume list", () => {
    const cards = diskCards([info("C:", 900 * GB, 300 * GB), info("D:", 1000 * GB, 100 * GB)], { "C:": status("C:", 900 * GB, 250 * GB) });
    expect(cards[1]).toMatchObject({ letter: "C:", free: 250 * GB, used: 650 * GB });
    expect(cards[0].free).toBe(350 * GB);
  });
});
