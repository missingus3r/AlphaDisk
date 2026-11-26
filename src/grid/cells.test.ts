import { expect, test } from "vitest";
import { allocateCells, type CellKind } from "./cells";

/** byCat with the given categories filled in (the rest zero). */
const cats = (m: Record<number, number>) => Array.from({ length: 10 }, (_, i) => m[i] ?? 0);
const count = (cells: CellKind[], k: CellKind) => cells.filter((c) => c === k).length;

test("allocates_proportionally", () => {
  expect(allocateCells(cats({ 0: 500, 1: 250 }), 1000, 750, 750, 8, true)).toEqual([0, 0, 0, 0, 1, 1, "free", "free"]);
});

test("analyzing_fills_unindexed_used", () => {
  expect(allocateCells(cats({ 0: 250 }), 1000, 750, 250, 4, true)).toEqual([0, "analyzing", "analyzing", "free"]);
});

test("tiny_nonzero_category_gets_one_cell", () => {
  const cells = allocateCells(cats({ 0: 990, 2: 10 }), 1000, 1000, 1000, 10, true);
  expect(count(cells, 0)).toBe(9);
  expect(count(cells, 2)).toBe(1);
  expect(cells).toEqual([0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
});

test("without_free_uses_sum", () => {
  // Capacity is ignored: the cells split the categories (and the not yet indexed part) only.
  expect(allocateCells(cats({ 3: 300, 5: 100 }), 1_000_000, 400, 400, 4, false)).toEqual([3, 3, 3, 5]);
  expect(allocateCells(cats({ 3: 300 }), 1_000_000, 400, 300, 4, false)).toEqual([3, 3, 3, "analyzing"]);
});

test("categories go from largest to smallest", () => {
  expect(allocateCells(cats({ 1: 100, 4: 300 }), 400, 400, 400, 4, true)).toEqual([4, 4, 4, 1]);
});

test("empty volume is all free, and nothing at all gives empty cells", () => {
  expect(allocateCells(cats({}), 1000, 0, 0, 3, true)).toEqual(["free", "free", "free"]);
  expect(allocateCells(cats({}), 0, 0, 0, 3, false)).toEqual(["free", "free", "free"]);
});

test("always_returns_exactly_cells", () => {
  let seed = 42;
  const rnd = () => {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    return seed / 2147483648;
  };
  for (let n = 0; n < 200; n++) {
    const byCat = Array.from({ length: 10 }, () => (rnd() < 0.4 ? 0 : Math.floor(rnd() ** 4 * 1e12)));
    const indexed = byCat.reduce((a, b) => a + b, 0);
    // Sometimes the index is ahead of the volume's own numbers (estimates), sometimes behind.
    const used = Math.floor(indexed * (0.5 + rnd()));
    const capacity = used + Math.floor(rnd() * 1e12);
    const cells = 1 + Math.floor(rnd() * 490);
    const withFree = rnd() < 0.7;
    const out = allocateCells(byCat, capacity, used, indexed, cells, withFree);
    expect(out.length).toBe(cells);
    // Every non-empty category is visible when there is room for all of them.
    const nonzero = byCat.filter((b) => b > 0).length;
    if (nonzero < cells) byCat.forEach((b, i) => b > 0 && expect(count(out, i)).toBeGreaterThan(0));
  }
});
