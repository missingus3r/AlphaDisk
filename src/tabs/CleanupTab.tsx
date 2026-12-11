import { sep, splitPath } from "../platform";
import { createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { onChange } from "../reactive";
import { recycleItems, reveal, rowPath } from "../actions";
import * as api from "../api";
import { abbreviatePath, formatCount, formatRelative, formatSize } from "../format";
import { t } from "../i18n";
import { MarkSummary } from "../list/FileList";
import type { CleanupGroup, EntryRow } from "../model";
import { activators, currentRow, filter, headerLetter, home, indexTick, lists, markAll, markers, marks, moveSelection, recyclers, resetsHeader, statuses, toggleMark, ui, unmark, volumeReset, type Item } from "../store";
import { toast } from "../widgets/toast";

/** Detection reruns over the whole index: refresh as slowly as Proyectos does. */
const REFRESH_MS = 4000;
/** Items drawn per group until «Mostrar más» (a temp folder can hold thousands). */
const PAGE = 150;
/** How many trailing path names say what an item is, per group (`node_modules` alone says nothing). */
const NAME_PARTS: Record<string, number> = { "browser-cache": 3, "stale-deps": 2 };
/** Tool caches with a name that says nothing alone (`pip\Cache`). */
const GENERIC = /^(cache|v3-cache)$/i;

/** A line of the list: a group's heading, one of its items, or the button that shows more of them. */
type Line = { kind: "head"; g: CleanupGroup } | { kind: "item"; g: CleanupGroup; r: EntryRow } | { kind: "more"; g: CleanupGroup; left: number };

/** What the user sees an item as: its last names («Default\Cache\Cache_Data»). */
function labelOf(g: CleanupGroup, r: EntryRow): string {
  const parts = splitPath(rowPath(r));
  const n = g.key === "tool-cache" ? (GENERIC.test(r.name) ? 2 : 1) : (NAME_PARTS[g.key] ?? 1);
  return parts.slice(-n).join(sep());
}

const itemOf = (g: CleanupGroup, r: EntryRow): Item => ({ key: r.key, path: rowPath(r), name: labelOf(g, r), alloc: r.alloc, volume: r.volume, cloud: r.cloud });

/**
 * Limpieza: groups of things that are usually safe to remove (temporary files, caches, crash dumps, old
 * downloads, idle projects' dependencies), each a collapsed heading with its total. Nothing comes marked: space marks an item (or a whole group from
 * its heading), Supr or the button at the bottom sends the marked ones to the Recycle Bin.
 */
export function CleanupTab() {
  const list = lists.cleanup;
  const [data, setData] = createSignal<CleanupGroup[]>([]);
  const [open, setOpen] = createSignal<Set<string>>(new Set());
  const [shown, setShown] = createSignal<Record<string, number>>({});
  const [loaded, setLoaded] = createSignal(false);
  let seq = 0;
  let body: HTMLDivElement | undefined;

  async function load() {
    const my = ++seq;
    const l = headerLetter();
    if (!l) {
      setData([]);
      setLoaded(true);
      return;
    }
    const f = filter("cleanup");
    try {
      const res = await api.cleanup(l, f);
      if (my !== seq) return;
      setData(res);
      setLoaded(true);
      // Marks of things that are gone leave; nothing is ever marked here (only by the user). A filtered reply
      // leaves out what is still there, so only a whole one says what is gone.
      if (f.trim()) return;
      const keys = new Set(res.flatMap((g) => g.items.map((r) => r.key)));
      unmark(
        "cleanup",
        [...marks("cleanup").keys()].filter((k) => !keys.has(k)),
      );
    } catch {
      if (my === seq) setLoaded(true);
    }
  }

  let refreshing = false;
  let dirty = false;
  let last = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  async function refresh() {
    const wait = last + REFRESH_MS - Date.now();
    if (refreshing || wait > 0) {
      dirty = true;
      if (!refreshing && !timer) timer = setTimeout(() => ((timer = undefined), refresh()), wait);
      return;
    }
    refreshing = true;
    dirty = false;
    last = Date.now();
    try {
      await load();
    } finally {
      refreshing = false;
    }
    if (dirty) refresh();
  }
  onCleanup(() => clearTimeout(timer));

  onChange(
    () => [headerLetter(), filter("cleanup").trim()],
    () => void load(),
  );
  onChange(indexTick, () => void refresh(), { defer: true });
  onChange(volumeReset, (r) => void (resetsHeader(r) && load()), { defer: true });

  const lines = createMemo<Line[]>(() => {
    const out: Line[] = [];
    for (const g of data()) {
      out.push({ kind: "head", g });
      if (g.action !== "recycle" || !open().has(g.key)) continue;
      const n = Math.min(g.items.length, shown()[g.key] ?? PAGE);
      for (let i = 0; i < n; i++) out.push({ kind: "item", g, r: g.items[i] });
      if (n < g.items.length) out.push({ kind: "more", g, left: g.items.length - n });
    }
    return out;
  });

  // The keyboard's row count follows the lines; a selection past the end moves to the last one.
  onChange(
    () => lines().length,
    (n) => {
      list.setCount(n);
      if (list.selected() >= n) list.setSelected(Math.max(0, n - 1));
    },
  );
  onChange(
    () => list.selected(),
    (i) => body?.querySelector<HTMLElement>(`[data-i="${i}"]`)?.scrollIntoView({ block: "nearest" }),
    { defer: true },
  );

  const isMarked = (r: EntryRow) => marks("cleanup").has(r.key);
  /** `none`, `some` or `all` of a group's items marked. */
  const state = (g: CleanupGroup): "none" | "some" | "all" => {
    let n = 0;
    for (const r of g.items) if (isMarked(r)) n++;
    return n === 0 ? "none" : n === g.items.length ? "all" : "some";
  };
  const markedItems = (): Item[] => [...marks("cleanup").values()];
  const markedBytes = () => markedItems().reduce((a, m) => a + m.alloc, 0);

  function toggleOpen(key: string) {
    setOpen((prev) => {
      const s = new Set(prev);
      if (!s.delete(key)) s.add(key);
      return s;
    });
  }
  /** A group's mark turns all its items on, or off when they all were. */
  function toggleGroup(g: CleanupGroup) {
    if (!g.items.length) return;
    if (state(g) === "all") unmark("cleanup", g.items.map((r) => r.key));
    else markAll("cleanup", g.items.map((r) => itemOf(g, r)));
  }
  const showMore = (key: string) => setShown((prev) => ({ ...prev, [key]: (prev[key] ?? PAGE) + PAGE }));
  const openBin = () => void api.openRecycleBin().catch((e) => toast(t(String(e)), { kind: "error" }));

  const current = () => lines()[list.selected()];
  function activate(i: number) {
    const ln = lines()[i];
    if (!ln) return;
    if (ln.kind === "more") return showMore(ln.g.key);
    if (ln.kind === "item") return void (ln.r.deleted ? toast(t("Ya no existe: se borró o se movió."), { kind: "error" }) : reveal(itemOf(ln.g, ln.r)));
    if (ln.g.action === "openRecycleBin") return openBin();
    toggleOpen(ln.g.key);
  }
  function mark() {
    const ln = current();
    if (!ln || ln.kind === "more") return;
    if (ln.kind === "head") return toggleGroup(ln.g);
    if (ln.r.deleted) return;
    toggleMark("cleanup", itemOf(ln.g, ln.r));
    moveSelection("cleanup", 1);
  }

  /** The note of the browser group goes into the question when one of its items is marked. */
  const browserNote = (items: Item[]): string | undefined => {
    const g = data().find((x) => x.key === "browser-cache");
    if (!g?.note || !g.items.some((r) => items.some((m) => m.key === r.key))) return undefined;
    return g.noteArg ? t("Cerrá {browser} antes: hay archivos en uso", { browser: g.noteArg }) : t(g.note);
  };
  async function recycleMarked() {
    const items = markedItems();
    if (!items.length) return;
    const report = await recycleItems(items, { note: browserNote(items) });
    if (!report) return;
    const settled = new Set([...report.recycled, ...report.deleted, ...report.unconfirmed, ...report.blocked.map(([p]) => p)]);
    unmark(
      "cleanup",
      items.filter((m) => settled.has(m.path) && m.key !== undefined).map((m) => m.key!),
    );
    void refresh();
  }

  activators.cleanup = () => activate(list.selected());
  markers.cleanup = mark;
  recyclers.cleanup = () => void recycleMarked();
  currentRow.cleanup = (): EntryRow | undefined => {
    const ln = current();
    return ln?.kind === "item" ? ln.r : undefined;
  };
  onCleanup(() => {
    delete activators.cleanup;
    delete markers.cleanup;
    delete recyclers.cleanup;
    delete currentRow.cleanup;
  });

  const indexing = () => Object.values(statuses()).some((s) => s.phase !== "ready" && s.phase !== "error");
  const total = () => data().reduce((a, g) => a + (g.action === "recycle" ? g.alloc : 0), 0);
  const noteOf = (g: CleanupGroup) => (g.noteArg ? t("Cerrá {browser} antes: hay archivos en uso", { browser: g.noteArg }) : g.note ? t(g.note) : "");
  const count = (g: CleanupGroup) => (g.items.length === 1 ? t("1 elemento") : t("{n} elementos", { n: formatCount(g.items.length) }));

  return (
    <div class="tab-body cleanup-tab">
      <Show
        when={data().length > 0}
        fallback={
          <div class="empty">
            <Show when={loaded()}>
              <Show
                when={!filter("cleanup").trim()}
                fallback={
                  <>
                    <p class="empty-title">{t("Nada coincide con «{q}»", { q: filter("cleanup").trim() })}</p>
                    <p class="empty-note">{t("Probá con menos palabras o sin filtros.")}</p>
                  </>
                }
              >
                <p class="empty-title">{t("No hay nada para limpiar")}</p>
                <p class="empty-note">
                  {indexing() ? t("Todavía se está analizando el disco: lo que encuentre aparece cuando termine.") : t("Acá aparecen los temporales, cachés, volcados y descargas viejas.")}
                </p>
              </Show>
            </Show>
          </div>
        }
      >
        <div class="list-head">
          <span>{t("{size} que se puede limpiar", { size: formatSize(total()) })}</span>
          <MarkSummary tab="cleanup" />
        </div>
        <div
          class="cleanup"
          tabindex={0}
          ref={(e) => {
            body = e;
            ui.list = e;
          }}
        >
          <For each={lines()}>
            {(ln, i) => {
              const sel = () => list.selected() === i();
              if (ln.kind === "head") {
                const g = ln.g;
                const bin = g.action === "openRecycleBin";
                return (
                  <div class={["cl-line cl-head", { selected: sel(), open: !bin && open().has(g.key), bin }]} data-i={i()} onMouseDown={() => list.setSelected(i())} onClick={() => activate(i())}>
                    <span class="cl-gutter" onClick={(e) => (e.stopPropagation(), toggleGroup(g))}>
                      <Show when={!bin}>
                        <span class={["cl-mark", { on: state(g) === "all", some: state(g) === "some" }]} />
                      </Show>
                    </span>
                    <svg class="type-chev cl-chev" viewBox="0 0 10 10" width="9" height="9" aria-hidden="true">
                      <path d="M3 2l3.5 3L3 8" />
                    </svg>
                    <div class="cl-title">
                      <span class="cl-name">{t(g.title)}</span>
                      <Show when={noteOf(g)}>
                        <span class="cl-note">{noteOf(g)}</span>
                      </Show>
                    </div>
                    <div class="cl-aside">
                      <Show when={bin} fallback={count(g)}>
                        <button class="text-btn" tabindex={-1} onMouseDown={(e) => e.preventDefault()} onClick={(e) => (e.stopPropagation(), openBin())}>
                          {t("Abrir la papelera")}
                        </button>
                      </Show>
                    </div>
                    <div class="cl-size">{formatSize(g.alloc)}</div>
                  </div>
                );
              }
              if (ln.kind === "more") {
                const g = ln.g;
                return (
                  <div class={["cl-line cl-more", { selected: sel() }]} data-i={i()} onMouseDown={() => list.setSelected(i())} onClick={() => activate(i())}>
                    <span />
                    <span />
                    <span class="cl-more-text">{t("Mostrar {n} más", { n: formatCount(Math.min(PAGE, ln.left)) })}</span>
                    <span />
                    <span />
                  </div>
                );
              }
              const { g, r } = ln;
              return (
                <div
                  class={["cl-line cl-item", { selected: sel(), marked: isMarked(r), deleted: r.deleted }]}
                  data-i={i()}
                  onMouseDown={() => list.setSelected(i())}
                  onDblClick={() => !r.deleted && void reveal(itemOf(g, r))}
                >
                  <span class="cl-gutter" onClick={() => !r.deleted && toggleMark("cleanup", itemOf(g, r))}>
                    <span class={["cl-mark", { on: isMarked(r) }]} />
                  </span>
                  <span />
                  <div class="cl-main">
                    <div class="cl-item-name">{labelOf(g, r)}</div>
                    <div class="cl-item-path">{abbreviatePath(r.dir, home())}</div>
                  </div>
                  <div class="cl-aside" title={r.mtime > 0 ? new Date(r.mtime * 1000).toLocaleString() : undefined}>
                    {r.mtime > 0 ? formatRelative(r.mtime, Date.now() / 1000) : ""}
                  </div>
                  <div class="cl-size cl-item-size">{formatSize(r.alloc)}</div>
                </div>
              );
            }}
          </For>
        </div>
        <div class="cl-foot">
          <span class="cl-foot-note">{markedItems().length ? "" : t("Nada viene marcado: elegí con espacio lo que quieras limpiar.")}</span>
          <button class="btn primary" disabled={markedItems().length === 0} onClick={() => void recycleMarked()}>
            {t("Mandar a la papelera ({size})", { size: formatSize(markedBytes()) })}
          </button>
        </div>
      </Show>
    </div>
  );
}
