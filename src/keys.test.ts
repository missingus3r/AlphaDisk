import { describe, expect, test } from "vitest";
import { barShortcuts, resolveKey, SHORTCUTS, type KeyInfo } from "./keys";
import { TAB_IDS } from "./model";

const key = (k: string, mods: Partial<Omit<KeyInfo, "key">> = {}): KeyInfo => ({ key: k, ctrl: false, alt: false, shift: false, ...mods });

describe("focus on the list", () => {
  const list = (k: KeyInfo, tab: Parameters<typeof resolveKey>[2] = "search") => resolveKey(k, "list", tab);

  test("letters start a search", () => {
    expect(list(key("f"))).toEqual({ type: "typeToSearch", text: "f" });
    expect(list(key("F", { shift: true }))).toEqual({ type: "typeToSearch", text: "F" });
    expect(list(key("ñ"))).toEqual({ type: "typeToSearch", text: "ñ" });
  });

  test("c groups where there is grouping, and types elsewhere", () => {
    expect(list(key("c"), "large")).toEqual({ type: "group" });
    expect(list(key("C", { shift: true }), "large")).toEqual({ type: "group" });
    expect(list(key("c"), "search")).toEqual({ type: "typeToSearch", text: "c" });
    expect(list(key("c"), "projects")).toEqual({ type: "typeToSearch", text: "c" });
  });

  test("single-key shortcuts", () => {
    expect(list(key("?", { shift: true }))).toEqual({ type: "help" });
    expect(list(key(" "))).toEqual({ type: "mark" });
    expect(list(key("Delete"))).toEqual({ type: "recycle" });
    expect(list(key("/"))).toEqual({ type: "focusFilter" });
    expect(list(key("Enter"))).toEqual({ type: "reveal" });
    expect(list(key("Enter", { ctrl: true }))).toEqual({ type: "open" });
    expect(list(key("Escape"))).toEqual({ type: "clear" });
    expect(list(key("ArrowDown"))).toEqual({ type: "move", by: 1 });
    expect(list(key("ArrowUp"))).toEqual({ type: "move", by: -1 });
  });

  test("1 to 8 pick the tabs in TabId order", () => {
    TAB_IDS.forEach((tab, i) => expect(list(key(String(i + 1)))).toEqual({ type: "tab", tab }));
    expect(TAB_IDS).toEqual(["search", "large", "folders", "types", "projects", "cleanup", "apps", "map"]);
  });

  test("Backspace goes up only in Carpetas and the Mapa", () => {
    expect(list(key("Backspace"), "folders")).toEqual({ type: "up" });
    expect(list(key("Backspace"), "map")).toEqual({ type: "up" });
    expect(list(key("Backspace"), "search")).toEqual({ type: "none" });
  });

  test("Esc goes up in the Mapa (it has no box to clear)", () => {
    expect(list(key("Escape"), "map")).toEqual({ type: "up" });
    expect(list(key("Escape"), "folders")).toEqual({ type: "clear" });
  });

  test("other non-printable keys do nothing", () => {
    expect(list(key("Shift", { shift: true }))).toEqual({ type: "none" });
    expect(list(key("F5"))).toEqual({ type: "none" });
    expect(list(key("Tab"))).toEqual({ type: "none" });
  });
});

describe("focus on the search box", () => {
  const search = (k: KeyInfo) => resolveKey(k, "search", "search");

  test("letters and shortcut letters type", () => {
    expect(search(key("c"))).toEqual({ type: "none" });
    expect(search(key("f"))).toEqual({ type: "none" });
    expect(search(key("1"))).toEqual({ type: "none" });
    expect(search(key(" "))).toEqual({ type: "none" });
    expect(search(key("/"))).toEqual({ type: "none" });
    expect(search(key("Backspace"))).toEqual({ type: "none" });
    expect(search(key("Delete"))).toEqual({ type: "none" });
  });

  test("arrows move the list and Enter acts", () => {
    expect(search(key("ArrowDown"))).toEqual({ type: "move", by: 1 });
    expect(search(key("ArrowUp"))).toEqual({ type: "move", by: -1 });
    expect(search(key("Enter"))).toEqual({ type: "reveal" });
    expect(search(key("Enter", { ctrl: true }))).toEqual({ type: "open" });
    expect(search(key("Escape"))).toEqual({ type: "clear" });
  });
});

describe("any focus", () => {
  test("Ctrl+F and Ctrl+K go to the search box", () => {
    for (const focus of ["search", "list"] as const) {
      expect(resolveKey(key("f", { ctrl: true }), focus, "large")).toEqual({ type: "focusSearch" });
      expect(resolveKey(key("K", { ctrl: true, shift: true }), focus, "large")).toEqual({ type: "focusSearch" });
    }
  });

  test("Ctrl+Alt (AltGr) never triggers anything", () => {
    for (const focus of ["search", "list"] as const) {
      for (const k of ["f", "k", "Enter", "ArrowDown", "1", "?", "@", "Delete", "Escape"]) {
        expect(resolveKey(key(k, { ctrl: true, alt: true }), focus, "folders")).toEqual({ type: "none" });
      }
    }
  });

  test("other Ctrl or Alt combinations are left to the system", () => {
    expect(resolveKey(key("c", { ctrl: true }), "list", "search")).toEqual({ type: "none" });
    expect(resolveKey(key("f", { alt: true }), "list", "search")).toEqual({ type: "none" });
  });
});

test("the bottom bar shows only what works in the tab", () => {
  const bar = (tab: Parameters<typeof barShortcuts>[0]) => barShortcuts(tab).map((s) => s.label);
  expect(bar("large")).toEqual(["mover", "mostrar", "marcar", "papelera", "filtrar", "agrupar", "atajos"]);
  expect(bar("search")).toEqual(["mover", "mostrar", "marcar", "papelera", "filtrar", "atajos"]);
  expect(bar("projects")).toEqual(["mover", "mostrar", "papelera", "filtrar", "atajos"]);
  expect(bar("cleanup")).toEqual(["mover", "mostrar", "marcar", "papelera", "filtrar", "atajos"]);
  expect(bar("types")).toEqual(["mover", "mostrar", "filtrar", "atajos"]);
  expect(bar("apps")).toEqual(["mover", "mostrar", "filtrar", "atajos"]);
  // The Mapa has no list to move through and no box to filter.
  expect(bar("map")).toEqual(["mostrar", "papelera", "subir", "atajos"]);
});

test("the help lists every shortcut with a label", () => {
  expect(SHORTCUTS.length).toBeGreaterThanOrEqual(12);
  for (const s of SHORTCUTS) {
    expect(s.keys.length).toBeGreaterThan(0);
    expect(s.label.length).toBeGreaterThan(0);
  }
});

test("the help's tab range ends at the last tab", () => {
  const range = SHORTCUTS.find((s) => s.label === "Cambiar de pestaña");
  expect(range?.keys).toEqual(["1", "…", String(TAB_IDS.length)]);
});
