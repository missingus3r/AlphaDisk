import { createMemo, createSignal, onCleanup, Show } from "solid-js";
import { onChange } from "../reactive";
import { revealSelected } from "../actions";
import * as api from "../api";
import { category } from "../categories";
import { abbreviatePath, formatCount } from "../format";
import { t } from "../i18n";
import { FileList, MarkSummary, type GroupHead } from "../list/FileList";
import { groupRows, type GroupMode } from "../list/group";
import type { EntryRow } from "../model";
import { currentRow, filter, groupMode, headerLetter, home, indexTick, lists, marks, resetsHeader, statuses, ui, volumeReset } from "../store";

const PAGE = 200;
/** Grouped views group this many of the largest files (the list is client-side). */
const GROUP_LIMIT = 1000;
/** Same pace as Buscar: index changes refresh the list at most this often. */
const REFRESH_MS = 1500;

/** Either a group header or a file. */
type Item = { head: GroupHead } | { row: EntryRow };

/**
 * Grandes: the biggest files of the header volume, filtered by the top box. Ungrouped it pages through
 * every match (by offset, so a refresh just asks again); grouped it takes the 1.000 largest and groups
 * them by category or folder.
 */
export function LargeTab() {
  const list = lists.large;
  const letter = () => headerLetter();
  const mode = (): GroupMode => groupMode();

  const pages = new Map<number, EntryRow[]>();
  const loading = new Set<number>();
  const [version, setVersion] = createSignal(0);
  const [total, setTotal] = createSignal(0);
  const [maxAlloc, setMaxAlloc] = createSignal(0);
  const [settled, setSettled] = createSignal(false);
  const [items, setItems] = createSignal<Item[]>([]);
  let seq = 0;
  let listEl: HTMLDivElement | undefined;
  /** The total on screen, for `need` (a signal read right after its write still gives the old value). */
  let totalNow = 0;

  /** What the view is of: a reply for another one is dropped. */
  const viewKey = () => `${letter()}|${filter("large").trim()}|${mode()}`;
  let key = "";

  const largest = (rows: EntryRow[], m = 0) => rows.reduce((a, r) => Math.max(a, r.alloc), m);
  /** Pages can land in the same tick: each one builds on the pending value, not on the last flushed one. */
  const absorb = (rows: EntryRow[]) => setMaxAlloc((m) => largest(rows, m));

  function buildItems(rows: EntryRow[]): Item[] {
    const m = mode();
    if (m === "none") return rows.map((row) => ({ row }));
    const out: Item[] = [];
    for (const g of groupRows(rows, m)) {
      const color = m === "category" ? category(Number(g.key)).color : undefined;
      const label = m === "category" ? t(g.label) : abbreviatePath(g.label, home());
      out.push({ head: { label, color, count: g.rows.length, bytes: g.bytes } });
      for (const row of g.rows) out.push({ row });
    }
    return out;
  }

  const isHead = (i: number) => "head" in (items()[i] ?? {});
  list.skip = isHead;

  /** Loads the view from its first rows. `keep`: a refresh of the same view, selection and scroll stay. */
  async function load(keep: boolean) {
    const my = ++seq;
    const l = letter();
    const k = viewKey();
    if (!keep) {
      key = k;
      setSettled(false);
    }
    if (!l) {
      totalNow = 0;
      setTotal(0);
      setItems([]);
      list.setCount(0);
      setSettled(true);
      return;
    }
    let res;
    try {
      res = await api.large(l, filter("large"), 0, mode() === "none" ? PAGE : GROUP_LIMIT);
    } catch {
      if (my === seq) setSettled(true);
      return;
    }
    if (my !== seq || k !== viewKey()) return;
    keep = keep && key === k;
    key = k;
    // Built here and used below: `items()` keeps the old list until the update is flushed.
    let built: Item[] = [];
    if (mode() === "none") {
      // Keep the other loaded pages on screen and swap each one when its fresh copy arrives.
      const old = keep ? [...pages.keys()].filter((p) => p !== 0 && p * PAGE < res.total) : [];
      for (const p of [...pages.keys()]) if (!old.includes(p)) pages.delete(p);
      loading.clear();
      pages.set(0, res.rows);
      let m = 0;
      for (const rows of pages.values()) m = largest(rows, m);
      setMaxAlloc(m);
      setItems([]);
      setVersion((v) => v + 1);
      for (const p of old) fetchPage(my, p);
    } else {
      pages.clear();
      loading.clear();
      setMaxAlloc(largest(res.rows));
      built = buildItems(res.rows);
      setItems(built);
    }
    totalNow = res.total;
    setTotal(res.total);
    const count = mode() === "none" ? res.total : built.length;
    list.setCount(count);
    if (keep) list.setSelected(Math.min(list.selected(), Math.max(0, count - 1)));
    else {
      list.setSelected(mode() === "none" ? 0 : Math.min(1, Math.max(0, count - 1)));
      if (listEl) listEl.scrollTop = 0;
    }
    setSettled(true);
    if (keep && mode() === "none") need(wanted[0], wanted[1]);
  }

  let wanted: [number, number] = [0, 0];

  function fetchPage(my: number, p: number) {
    const l = letter();
    if (!l) return;
    loading.add(p);
    api
      .large(l, filter("large"), p * PAGE, PAGE)
      .then((res) => {
        if (my !== seq) return;
        loading.delete(p);
        pages.set(p, res.rows);
        absorb(res.rows);
        setVersion((v) => v + 1);
      })
      .catch(() => my === seq && loading.delete(p));
  }

  function need(from: number, to: number) {
    wanted = [from, to];
    if (mode() !== "none") return;
    for (let p = Math.floor(from / PAGE); p * PAGE < Math.min(to, totalNow); p++) if (!pages.has(p) && !loading.has(p)) fetchPage(seq, p);
  }

  // One refresh at a time and at most every REFRESH_MS: a disk that changes all the time never starves a load.
  let refreshing = false;
  let dirty = false;
  let lastRefresh = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  async function refresh() {
    const wait = lastRefresh + REFRESH_MS - Date.now();
    if (refreshing || wait > 0) {
      dirty = true;
      if (!refreshing && !timer) timer = setTimeout(() => ((timer = undefined), refresh()), wait);
      return;
    }
    refreshing = true;
    dirty = false;
    lastRefresh = Date.now();
    try {
      await load(true);
    } finally {
      refreshing = false;
    }
    if (dirty) refresh();
  }
  onCleanup(() => clearTimeout(timer));
  onCleanup(() => {
    if (list.skip === isHead) list.skip = undefined;
  });

  const row = (i: number): EntryRow | undefined => {
    if (mode() === "none") {
      version();
      return pages.get(Math.floor(i / PAGE))?.[i % PAGE];
    }
    const it = items()[i];
    return it && "row" in it ? it.row : undefined;
  };
  currentRow.large = () => (count() > 0 ? row(list.selected()) : undefined);
  onCleanup(() => delete currentRow.large);
  const head = (i: number): GroupHead | undefined => {
    const it = mode() === "none" ? undefined : items()[i];
    return it && "head" in it ? it.head : undefined;
  };

  // A new view (volume, filter or grouping) starts from the top; live changes refresh it in place.
  onChange(viewKey, () => void load(false));
  onChange(indexTick, () => void refresh(), { defer: true });
  onChange(volumeReset, (r) => void (resetsHeader(r) && load(false)), { defer: true });

  const count = () => (mode() === "none" ? total() : items().length);
  const shown = createMemo(() => (mode() === "none" ? total() : Math.min(total(), GROUP_LIMIT)));
  const indexing = () => Object.values(statuses()).some((s) => s.phase !== "ready" && s.phase !== "error");
  const q = () => filter("large").trim();

  const caption = () => {
    const n = total() === 1 ? t("1 archivo") : t("{n} archivos", { n: formatCount(total()) });
    if (mode() === "none") return n;
    const by = mode() === "category" ? t("agrupados por tipo") : t("agrupados por carpeta");
    return total() > shown() ? t("Los {n} más grandes, {by}", { n: formatCount(shown()), by }) : `${n}, ${by}`;
  };

  return (
    <div class="tab-body large-tab">
      <Show
        when={count() > 0}
        fallback={
          <div class="empty">
            <Show when={settled()}>
              <p class="empty-title">{q() ? t("Nada coincide con «{q}»", { q: q() }) : t("Todavía no hay archivos para mostrar")}</p>
              <p class="empty-note">{indexing() ? t("Todavía se está analizando el disco: lo que encuentre aparece cuando termine.") : q() ? t("Probá con menos palabras o sin filtros.") : ""}</p>
            </Show>
          </div>
        }
      >
        <div class="list-head">
          <span>{caption()}</span>
          <MarkSummary tab="large" />
        </div>
        <FileList
          ref={(e) => {
            listEl = e;
            ui.list = e;
          }}
          total={count()}
          row={row}
          head={head}
          need={need}
          maxAlloc={maxAlloc()}
          selected={list.selected()}
          isMarked={(r) => marks("large").has(r.key)}
          onSelect={(i) => !isHead(i) && list.setSelected(i)}
          onActivate={(i) => !isHead(i) && revealSelected("large")}
        />
      </Show>
    </div>
  );
}
