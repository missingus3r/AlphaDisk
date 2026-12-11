import { flush } from "solid-js";
import { describe, expect, test } from "vitest";
import { anyMarked, clearMarks, markAll, marks, marksAfterReset, toggleMark, type Item } from "./store";

const item = (key: number, path: string, volume?: string): Item => ({ key, path, name: path.split("\\").pop()!, alloc: 1, volume });

describe("a volume's index replaced", () => {
  test("only that volume's marks go", () => {
    const marks = new Map<number, Item>([
      [1, item(1, "C:\\a.txt", "C:")],
      [2, item(2, "G:\\b.txt", "G:")],
      // Without a volume the path says which one it is.
      [3, item(3, "g:\\c.txt")],
    ]);
    expect([...marksAfterReset(marks, "G:").keys()]).toEqual([1]);
    expect([...marksAfterReset(marks, "c:").keys()]).toEqual([2, 3]);
  });

  test("marks of other volumes stay the same map", () => {
    const marks = new Map<number, Item>([[1, item(1, "C:\\a.txt", "C:")]]);
    expect(marksAfterReset(marks, "G:")).toBe(marks);
  });
});

describe("anyMarked", () => {
  // Writes land on the next flush (Solid 2 batches them): `flush()` applies them before each look.
  test("anyMarked follows every tab", () => {
    const it = item(7, "C:\\x.bin", "C:");
    expect(anyMarked()).toBe(false);
    toggleMark("search", it);
    flush();
    expect(anyMarked()).toBe(true);
    toggleMark("search", it);
    flush();
    expect(anyMarked()).toBe(false);
    markAll("cleanup", [it]);
    flush();
    expect(anyMarked()).toBe(true);
    clearMarks();
    flush();
    expect(anyMarked()).toBe(false);
  });

  test("changes in one tick build on each other", () => {
    const a = item(1, "C:\\a.bin", "C:");
    const b = item(2, "C:\\b.bin", "C:");
    toggleMark("large", a);
    toggleMark("large", b);
    toggleMark("large", a);
    flush();
    expect([...marks("large").keys()]).toEqual([2]);
    clearMarks();
    flush();
  });
});
