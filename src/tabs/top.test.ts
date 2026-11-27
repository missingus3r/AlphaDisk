import { expect, test } from "vitest";
import type { EntryRow } from "../model";
import { mergeTop } from "./top";

const row = (volume: string, name: string, alloc: number): EntryRow => ({
  key: alloc,
  id: alloc,
  name,
  dir: volume,
  isDir: false,
  size: alloc,
  alloc,
  mtime: 0,
  cat: 9,
  volume,
  cloud: false,
  deleted: false,
});

test("the largest files of several disks, from the heaviest", () => {
  const c = [row("C:", "a", 90), row("C:", "b", 40), row("C:", "c", 10)];
  const d = [row("D:", "x", 70), row("D:", "y", 50)];
  expect(mergeTop([c, d], 100).map((r) => r.name)).toEqual(["a", "x", "y", "b", "c"]);
});

test("cut at n", () => {
  const c = [row("C:", "a", 90), row("C:", "b", 40)];
  const d = [row("D:", "x", 70), row("D:", "y", 50)];
  expect(mergeTop([c, d], 3).map((r) => r.name)).toEqual(["a", "x", "y"]);
});

test("nothing indexed yet: nothing", () => {
  expect(mergeTop([], 100)).toEqual([]);
  expect(mergeTop([[], []], 100)).toEqual([]);
});
