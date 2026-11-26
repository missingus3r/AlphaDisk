// What changes on Linux: `/` paths compared exactly, the root of a Unix volume, and Linux's names for things.
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { dropNested, rowPath } from "./actions";
import { abbreviatePath } from "./format";
import type { EntryRow } from "./model";
import { joinPath, pathKey, setOs, splitPath } from "./platform";
import type { Item } from "./store";

const row = (dir: string, name: string) => ({ dir, name }) as EntryRow;
const item = (path: string): Item => ({ key: 0, path, name: path, alloc: 1, volume: "/" });

beforeEach(() => setOs("linux"));
afterEach(() => setOs("windows"));

describe("Linux paths", () => {
  test("rows join with / and the root rows are their mount point", () => {
    expect(rowPath(row("/home/usuario", "año ñandú.txt"))).toBe("/home/usuario/año ñandú.txt");
    expect(rowPath(row("/", "etc"))).toBe("/etc");
    expect(rowPath(row("", "/"))).toBe("/");
    expect(rowPath(row("", "/home"))).toBe("/home");
    expect(rowPath(row("/tmp", "con\\barra"))).toBe("/tmp/con\\barra");
  });

  test("names keep their case and a backslash is part of a name", () => {
    expect(pathKey("/home/A/")).toBe("/home/A");
    expect(pathKey("/")).toBe("/");
    expect(splitPath("/home/u/x")).toEqual(["home", "u", "x"]);
    expect(joinPath("/", "x")).toBe("/x");
  });

  test("dropNested looks at folders with / and case", () => {
    const got = dropNested([item("/a/b.txt"), item("/a"), item("/ab"), item("/A"), item("/a/c/d"), item("/a/")]);
    expect(got.map((i) => i.path)).toEqual(["/a", "/ab", "/A"]);
  });

  test("the home becomes ~", () => {
    expect(abbreviatePath("/home/usuario/Descargas", "/home/usuario")).toBe("~/Descargas");
    expect(abbreviatePath("/home/usuario", "/home/usuario/")).toBe("~");
    expect(abbreviatePath("/home/Usuario/x", "/home/usuario")).toBe("/home/Usuario/x");
    expect(abbreviatePath("/home/usuario2/x", "/home/usuario")).toBe("/home/usuario2/x");
  });
});
