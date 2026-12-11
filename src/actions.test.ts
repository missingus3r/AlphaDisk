import { flush } from "solid-js";
import { beforeEach, describe, expect, test, vi } from "vitest";

// The backend is mocked: these tests check what the interface asks for and when.
vi.mock("./api", () => ({
  checkProtected: vi.fn(),
  recycle: vi.fn(),
  revealPath: vi.fn(),
  openPath: vi.fn(),
  openRecycleBin: vi.fn(),
}));

import * as api from "./api";
import { confirmMessage, dropNested, itemOf, openItem, recycleFrom, recycleHeavy, recycleItems, regenerateNote, reveal, rowPath } from "./actions";
import type { EntryRow, RecycleReport } from "./model";
import { clearMarks, marks, toggleMark, type Item } from "./store";
import { answerConfirm, pendingConfirm } from "./widgets/confirm";
import { currentToast, dismissToast } from "./widgets/toast";

const mocked = api as unknown as Record<"checkProtected" | "recycle" | "revealPath" | "openPath", ReturnType<typeof vi.fn>>;

const GB = 1024 ** 3;
const item = (path: string, alloc = 1024, key?: number): Item => ({ path, name: path.split("\\").pop() || path, alloc, key });
const report = (r: Partial<RecycleReport>): RecycleReport => ({ recycled: [], failed: [], blocked: [], deleted: [], unconfirmed: [], ...r });

/** Waits until the confirmation is up (the flow awaits the backend first). */
async function confirmShown() {
  for (let i = 0; i < 20 && !pendingConfirm(); i++) await Promise.resolve();
  return pendingConfirm();
}

beforeEach(() => {
  vi.clearAllMocks();
  answerConfirm(false);
  dismissToast();
  clearMarks();
});

describe("paths of rows", () => {
  const row = (dir: string, name: string) => ({ dir, name }) as EntryRow;

  test("a file is its folder and its name", () => {
    expect(rowPath(row("C:\\Users\\usuario", "año ñandú😀.txt"))).toBe("C:\\Users\\usuario\\año ñandú😀.txt");
    expect(rowPath(row("C:", "Windows"))).toBe("C:\\Windows");
  });

  test("the root row is the drive", () => {
    expect(rowPath(row("", "C:"))).toBe("C:\\");
  });

  test("an item keeps key, name and size", () => {
    const r = { key: 7, dir: "D:\\x", name: "a.bin", alloc: 4096, volume: "D:" } as EntryRow;
    expect(itemOf(r)).toEqual({ key: 7, path: "D:\\x\\a.bin", name: "a.bin", alloc: 4096, volume: "D:" });
  });
});

describe("dropNested", () => {
  test("drops what is inside another item and repeated paths", () => {
    const got = dropNested([item("C:\\a\\b.txt"), item("C:\\a"), item("C:\\ab"), item("c:\\A"), item("C:\\a\\c\\d")]);
    expect(got.map((i) => i.path)).toEqual(["C:\\a", "C:\\ab"]);
  });
});

describe("confirmMessage", () => {
  test("count and total size, as the brief writes it", () => {
    expect(confirmMessage(3, 1.5 * GB)).toBe("¿Mandar 3 elementos (1,5 GB) a la papelera?");
    expect(confirmMessage(1200, GB)).toBe("¿Mandar 1.200 elementos (1 GB) a la papelera?");
    expect(confirmMessage(1, 12 * 1024)).toBe("¿Mandar 1 elemento (12 KB) a la papelera?");
  });
});

describe("recycleItems", () => {
  test("asks first, with the count and size, and recycles only after a yes", async () => {
    mocked.checkProtected.mockResolvedValue([]);
    mocked.recycle.mockResolvedValue(report({ recycled: ["C:\\t\\a", "C:\\t\\b"] }));
    const run = recycleItems([item("C:\\t\\a", GB), item("C:\\t\\b", GB / 2)]);
    const c = await confirmShown();
    expect(c?.message).toBe("¿Mandar 2 elementos (1,5 GB) a la papelera?");
    expect(c?.ok).toBe("Mandar a la papelera");
    expect(mocked.recycle).not.toHaveBeenCalled();
    answerConfirm(true);
    const r = await run;
    expect(mocked.recycle).toHaveBeenCalledWith(["C:\\t\\a", "C:\\t\\b"]);
    expect(r?.recycled).toHaveLength(2);
    expect(currentToast()?.text).toBe("2 elementos en la papelera (1,5 GB).");
  });

  test("items on a cloud drive come with a warning: there is no Recycle Bin there", async () => {
    mocked.checkProtected.mockResolvedValue([]);
    const run = recycleItems([{ ...item("G:\\Mi unidad\\viejo.zip", GB), cloud: true }, item("C:\\t\\a")]);
    const c = await confirmShown();
    const warning = c?.sections?.find((s) => s.title === "Sin papelera");
    expect(warning?.items).toEqual([
      { label: "viejo.zip", note: "Está en una unidad de la nube, que no tiene papelera: Windows va a preguntar antes de borrarlo para siempre." },
    ]);
    answerConfirm(false);
    await run;
    // Local items only: no warning.
    const local = recycleItems([item("C:\\t\\a")]);
    expect((await confirmShown())?.sections?.some((s) => s.title === "Sin papelera")).toBe(false);
    answerConfirm(false);
    await local;
  });

  test("an item keeps whether its row is on a cloud drive", () => {
    expect(itemOf({ key: 1, dir: "G:\\x", name: "a", alloc: 1, volume: "G:", cloud: true } as EntryRow).cloud).toBe(true);
  });

  test("a no recycles nothing", async () => {
    mocked.checkProtected.mockResolvedValue([]);
    const run = recycleItems([item("C:\\t\\a")]);
    await confirmShown();
    answerConfirm(false);
    expect(await run).toBeNull();
    expect(mocked.recycle).not.toHaveBeenCalled();
  });

  test("protected items are shown with their reason and left out", async () => {
    mocked.checkProtected.mockResolvedValue([["C:\\pagefile.sys", "Es un archivo de sistema de Windows."]]);
    mocked.recycle.mockResolvedValue(report({ recycled: ["C:\\t\\a"] }));
    const run = recycleItems([item("C:\\pagefile.sys", 8 * GB), item("C:\\t\\a", 1024)]);
    const c = await confirmShown();
    // The count and size are of what will go.
    expect(c?.message).toBe("¿Mandar 1 elemento (1 KB) a la papelera?");
    const blocked = c?.sections?.find((s) => s.title === "Quedan afuera");
    expect(blocked?.items).toEqual([{ label: "pagefile.sys", note: "Es un archivo de sistema de Windows." }]);
    answerConfirm(true);
    await run;
    expect(mocked.recycle).toHaveBeenCalledWith(["C:\\t\\a"]);
  });

  test("when everything is protected nothing is asked or sent", async () => {
    mocked.checkProtected.mockResolvedValue([["C:\\Windows\\win.ini", "Es parte de Windows."]]);
    expect(await recycleItems([item("C:\\Windows\\win.ini")])).toEqual(report({ blocked: [["C:\\Windows\\win.ini", "Es parte de Windows."]] }));
    expect(pendingConfirm()).toBeNull();
    expect(mocked.recycle).not.toHaveBeenCalled();
    expect(currentToast()?.text).toBe("«win.ini» no se puede mandar a la papelera. Es parte de Windows.");
    expect(currentToast()?.kind).toBe("error");
  });

  test("failures are listed at the end", async () => {
    mocked.checkProtected.mockResolvedValue([]);
    mocked.recycle.mockResolvedValue(report({ recycled: ["C:\\t\\a"], failed: [["C:\\t\\b", "El archivo está en uso."]] }));
    const run = recycleItems([item("C:\\t\\a"), item("C:\\t\\b")]);
    await confirmShown();
    answerConfirm(true);
    for (let i = 0; i < 20 && pendingConfirm()?.ok !== "Entendido"; i++) await Promise.resolve();
    const summary = pendingConfirm();
    expect(summary?.message).toBe("1 de 2 elementos está en la papelera.");
    expect(summary?.single).toBe(true);
    expect(summary?.sections?.[0]).toEqual({ title: "No se pudieron mandar", items: [{ label: "b", note: "El archivo está en uso." }] });
    answerConfirm(true);
    await run;
  });

  test("what left its place without Windows saying where is not called recycled", async () => {
    mocked.checkProtected.mockResolvedValue([]);
    mocked.recycle.mockResolvedValue(report({ recycled: ["C:\\t\\a"], unconfirmed: ["C:\\t\\b"] }));
    const run = recycleItems([item("C:\\t\\a"), item("C:\\t\\b")]);
    await confirmShown();
    answerConfirm(true);
    for (let i = 0; i < 20 && pendingConfirm()?.ok !== "Entendido"; i++) await Promise.resolve();
    const summary = pendingConfirm();
    expect(summary?.message).toBe("1 de 2 elementos está en la papelera.");
    expect(summary?.sections).toEqual([
      { title: "Ya no están en su lugar", items: [{ label: "b", note: "Windows no confirmó si fue a la papelera: fijate ahí antes de darlo por perdido." }] },
    ]);
    answerConfirm(true);
    expect((await run)?.unconfirmed).toEqual(["C:\\t\\b"]);
  });
});

describe("recycleFrom", () => {
  test("unmarks what can never go", async () => {
    toggleMark("folders", item("C:\\pagefile.sys", 10, 3));
    toggleMark("folders", item("C:\\Windows", 10, 4));
    // The marks were made before the key press (Solid 2 applies writes on the next flush).
    flush();
    mocked.checkProtected.mockResolvedValue([
      ["C:\\pagefile.sys", "Es un archivo de sistema de Windows."],
      ["C:\\Windows", "Es parte de Windows."],
    ]);
    const run = recycleFrom("folders");
    for (let i = 0; i < 20 && !pendingConfirm(); i++) await Promise.resolve();
    // A notice (nothing to ask), not a question.
    expect(pendingConfirm()?.message).toBe("Nada de esto se puede mandar a la papelera.");
    answerConfirm(true);
    await run;
    expect(mocked.recycle).not.toHaveBeenCalled();
    expect(marks("folders").size).toBe(0);
  });

  test("acts on the marks of the tab and unmarks what went", async () => {
    toggleMark("large", item("C:\\t\\a", 10, 1));
    toggleMark("large", item("C:\\t\\b", 10, 2));
    toggleMark("search", item("C:\\t\\z", 10, 9));
    flush();
    mocked.checkProtected.mockResolvedValue([]);
    mocked.recycle.mockResolvedValue(report({ recycled: ["C:\\t\\a"], failed: [["C:\\t\\b", "En uso."]] }));
    const run = recycleFrom("large");
    await confirmShown();
    answerConfirm(true);
    for (let i = 0; i < 20 && pendingConfirm()?.ok !== "Entendido"; i++) await Promise.resolve();
    answerConfirm(true);
    await run;
    expect(mocked.recycle).toHaveBeenCalledWith(["C:\\t\\a", "C:\\t\\b"]);
    expect([...marks("large").keys()]).toEqual([2]);
    expect([...marks("search").keys()]).toEqual([9]);
  });
});

describe("open and reveal", () => {
  test("errors become a toast", async () => {
    mocked.revealPath.mockRejectedValue("Ya no existe: se borró o se movió.");
    await reveal(item("C:\\t\\a.txt"));
    expect(currentToast()).toMatchObject({ kind: "error", text: "No se pudo mostrar «a.txt» en el Explorador. Ya no existe: se borró o se movió." });
    mocked.openPath.mockResolvedValue(undefined);
    dismissToast();
    await openItem(item("C:\\t\\a.txt"));
    expect(mocked.openPath).toHaveBeenCalledWith("C:\\t\\a.txt");
    expect(currentToast()).toBeNull();
  });
});

describe("heavy folders of a project", () => {
  test("each command is named once, joined with a middle dot", () => {
    expect(regenerateNote(["npm install", "cargo build", "npm install"])).toBe("Se regeneran con: npm install · cargo build");
  });

  test("the question says how they come back, and a no sends nothing", async () => {
    mocked.checkProtected.mockResolvedValue([]);
    const run = recycleHeavy([item("C:\p\node_modules", GB), item("C:\p\dist", GB)], ["npm install", "npm run build"]);
    const c = await confirmShown();
    expect(c?.message).toBe("¿Mandar 2 elementos (2 GB) a la papelera? Se regeneran con: npm install · npm run build");
    answerConfirm(false);
    expect(await run).toBeNull();
    expect(mocked.recycle).not.toHaveBeenCalled();
  });
});
