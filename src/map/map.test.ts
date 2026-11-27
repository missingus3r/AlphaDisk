import { describe, expect, test } from "vitest";
import type { MapNode } from "../model";
import { HEAD, hitTest, layoutMap } from "./layout";
import { squarify, type Rect } from "./squarify";

const EPS = 1e-6;
const area = (r: Rect) => r.w * r.h;
const inside = (r: Rect, o: Rect) => r.x >= o.x - EPS && r.y >= o.y - EPS && r.x + r.w <= o.x + o.w + EPS && r.y + r.h <= o.y + o.h + EPS;
const overlap = (a: Rect, b: Rect) => Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x)) * Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));

describe("squarify", () => {
  const box: Rect = { x: 10, y: 20, w: 600, h: 400 };
  const sizes = [500, 433, 300, 120, 120, 80, 61, 30, 9, 5, 1];

  test("areas proportional to the sizes, in the order given", () => {
    const rects = squarify(sizes, box);
    expect(rects).toHaveLength(sizes.length);
    const total = sizes.reduce((a, b) => a + b, 0);
    rects.forEach((r, i) => expect(area(r)).toBeCloseTo((sizes[i] / total) * area(box), 6));
  });

  test("everything inside the rectangle and nothing on top of anything else", () => {
    const rects = squarify(sizes, box);
    for (const r of rects) expect(inside(r, box)).toBe(true);
    for (let i = 0; i < rects.length; i++) for (let j = i + 1; j < rects.length; j++) expect(overlap(rects[i], rects[j])).toBeLessThan(EPS);
  });

  test("unsorted sizes keep their positions; empty ones get no area", () => {
    const rects = squarify([1, 0, 9], box);
    expect(area(rects[1])).toBe(0);
    expect(area(rects[2])).toBeCloseTo(area(box) * 0.9, 6);
  });

  test("blocks come out close to square", () => {
    const rects = squarify([1, 1, 1, 1], { x: 0, y: 0, w: 200, h: 200 });
    for (const r of rects) expect(Math.max(r.w / r.h, r.h / r.w)).toBeCloseTo(1, 6);
  });

  test("nothing to place or no room: no areas", () => {
    expect(squarify([], box)).toEqual([]);
    expect(squarify([0, 0], box).every((r) => area(r) === 0)).toBe(true);
    expect(squarify([5], { x: 0, y: 0, w: 0, h: 10 }).every((r) => area(r) === 0)).toBe(true);
  });
});

const n = (parent: number, name: string, alloc: number, isDir = false, id: number | null = 1): MapNode => ({ id, parent, name, alloc, cat: 9, isDir, rest: 0 });

describe("layoutMap", () => {
  // Root (0) with a big folder (1) holding two files (2, 3), a file (4) and a tiny folder (5) with a file (6).
  const nodes: MapNode[] = [n(-1, "C:", 1000, true), n(0, "Users", 700, true), n(1, "a.mp4", 500), n(1, "b.zip", 200), n(0, "pagefile.sys", 299), n(0, "x", 1, true), n(5, "y.txt", 1)];
  const r: Rect = { x: 0, y: 0, w: 800, h: 500 };

  test("the folder shown fills the rectangle; its children are the first boxes", () => {
    const boxes = layoutMap(nodes, r);
    expect(boxes.find((b) => b.node === 0)).toBeUndefined();
    const top = boxes.filter((b) => b.depth === 0);
    expect(top.map((b) => b.node).sort()).toEqual([1, 4, 5]);
    for (const b of top) expect(inside(b, r)).toBe(true);
  });

  test("an open folder has a title strip and its children inside, under it", () => {
    const boxes = layoutMap(nodes, r);
    const users = boxes.find((b) => b.node === 1)!;
    expect(users.head).toBe(true);
    const inner: Rect = { x: users.x, y: users.y + HEAD, w: users.w, h: users.h - HEAD };
    for (const k of boxes.filter((b) => b.node === 2 || b.node === 3)) {
      expect(k.depth).toBe(1);
      expect(inside(k, inner)).toBe(true);
    }
  });

  test("a folder too small to show what it holds is drawn whole", () => {
    const boxes = layoutMap(nodes, r);
    const tiny = boxes.find((b) => b.node === 5);
    if (tiny) expect(tiny.head).toBe(false);
    expect(boxes.find((b) => b.node === 6)).toBeUndefined();
  });

  test("parents come before their children", () => {
    const boxes = layoutMap(nodes, r);
    const at = (node: number) => boxes.findIndex((b) => b.node === node);
    expect(at(1)).toBeLessThan(at(2));
    expect(at(1)).toBeLessThan(at(3));
  });

  test("hitTest gives the deepest box under the point, or nothing outside", () => {
    const boxes = layoutMap(nodes, r);
    const file = boxes.find((b) => b.node === 2)!;
    expect(hitTest(boxes, file.x + file.w / 2, file.y + file.h / 2)?.node).toBe(2);
    const users = boxes.find((b) => b.node === 1)!;
    // The title strip belongs to the folder.
    expect(hitTest(boxes, users.x + users.w / 2, users.y + 3)?.node).toBe(1);
    expect(hitTest(boxes, -5, -5)).toBeUndefined();
  });
});
