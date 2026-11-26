import { describe, expect, test } from "vitest";
import { marksAfterReset, type Item } from "./store";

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
