import { expect, test } from "vitest";
import type { EntryRow } from "../model";
import { groupRows, nextGroupMode } from "./group";

const row = (name: string, dir: string, alloc: number, cat: number): EntryRow => ({
  key: 0, id: 0, name, dir, isDir: false, size: alloc, alloc, mtime: 0, cat, volume: "C:", cloud: false, deleted: false,
});

const rows = [
  row("a.mp4", "C:\v", 500, 0),
  row("b.png", "C:\p", 300, 1),
  row("c.mp4", "C:\p", 250, 0),
  row("d.txt", "C:\v", 40, 2),
];

test("none gives a single group in the given order", () => {
  const g = groupRows(rows, "none");
  expect(g).toHaveLength(1);
  expect(g[0].rows.map((r) => r.name)).toEqual(["a.mp4", "b.png", "c.mp4", "d.txt"]);
  expect(g[0].bytes).toBe(1090);
});

test("by category: groups by bytes, rows keep their order", () => {
  const g = groupRows(rows, "category");
  expect(g.map((x) => [x.key, x.bytes])).toEqual([["0", 750], ["1", 300], ["2", 40]]);
  expect(g[0].rows.map((r) => r.name)).toEqual(["a.mp4", "c.mp4"]);
  expect(g[0].label).toBe("Video y audio");
});

test("by folder: groups by bytes", () => {
  const g = groupRows(rows, "folder");
  expect(g.map((x) => [x.label, x.bytes])).toEqual([["C:\v", 540], ["C:\p", 550]].sort((a, b) => (b[1] as number) - (a[1] as number)));
  expect(g[0].label).toBe("C:\p");
});

test("empty list has no groups", () => {
  expect(groupRows([], "category")).toEqual([]);
});

test("c cycles none, category, folder", () => {
  expect(nextGroupMode("none")).toBe("category");
  expect(nextGroupMode("category")).toBe("folder");
  expect(nextGroupMode("folder")).toBe("none");
});
