import { createSignal, For, Match, onCleanup, onSettled, Switch } from "solid-js";
import { onChange } from "../reactive";
import { revealSelected } from "../actions";
import * as api from "../api";
import { formatCount } from "../format";
import { t } from "../i18n";
import { FileList, MarkSummary } from "../list/FileList";
import { SEARCH_SORTS, type EntryRow, type SearchPage, type SortKey } from "../model";
import { mergeTop } from "./top";
import { currentRow, filter, indexTick, lists, localLetters, marks, searchSort, setFilter, setSearchSort, statuses, ui, volumeReset } from "../store";

const PAGE = 200;
/** Index changes refresh the results at most this often (plus the backend's 500 ms: under 2 s). */
const REFRESH_MS = 1500;

/** Examples of the search syntax shown while the box is empty; a click adds one to the box. */
const EXAMPLES = ["ext:pdf", "tipo:video", ">1gb", "en:Desktop", "fecha:semana"];
/** With the box empty the list shows this many of the largest files of every local disk. */
const TOP = 100;

/** The examples above the top 100, as quiet words like the order of the results: a click adds one to the box. */
function ExampleChoice(props: { add: (ex: string) => void }) {
  return (
    <span class="sort">
      <span class="sort-lead">{t("probá")}</span>
      <For each={EXAMPLES}>
        {(ex) => (
          <button class="sort-opt" tabindex={-1} onMouseDown={(e) => e.preventDefault()} onClick={() => props.add(ex)}>
            {ex}
          </button>
        )}
      </For>
    </span>
  );
}

/** The order of the results as plain words: the one in use brighter and heavier, a click picks another. */
function SortChoice() {
  return (
    <span class="sort" role="radiogroup" aria-label={t("Orden de los resultados")}>
      <span class="sort-lead">{t("ordenar por")}</span>
      <For each={SEARCH_SORTS}>
        {(s) => (
          <button
            class={["sort-opt", { active: searchSort() === s.key }]}
            role="radio"
            aria-checked={searchSort() === s.key ? "true" : "false"}
            data-text={t(s.label)}
            tabindex={-1}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => setSearchSort(s.key)}
          >
            {t(s.label)}
          </button>
        )}
      </For>
    </span>
  );
}

/**
 * Buscar: every input runs `search` over all the volumes. Replies of an older search are dropped
 * (by request order and by `gen`); the rest of the rows come by pages of 200 while scrolling. With the box
 * empty it shows the 100 largest files of the local disks (Drive adds nothing to free up).
 */
export function SearchTab() {
  const list = lists.search;
  const query = () => filter("search");

  // Pages of the current search, by page number. `version` makes the rows reactive.
  const pages = new Map<number, EntryRow[]>();
  const loading = new Set<number>();
  const [version, setVersion] = createSignal(0);
  const [total, setTotal] = createSignal(0);
  const [maxAlloc, setMaxAlloc] = createSignal(0);
  /**
   * The query and order whose reply is on screen (or failed). Until the reply to a new one lands the view is not
   * settled and «Nada coincide» waits; a refresh of the same one keeps what is on screen. Derived, not written when
   * a search starts: the screen never shows the new query with a stale «settled».
   */
  const [answered, setAnswered] = createSignal<string | null>(null);
  const viewOf = (q: string, sort: SortKey) => `${sort}|${q}`;
  const settled = () => answered() === viewOf(query(), searchSort());
  const [top, setTop] = createSignal<EntryRow[]>([]);
  let gen = 0;
  let seq = 0;
  let fresh = false;
  let listEl: HTMLDivElement | undefined;
  /** The total of the search on screen, for `need` (a signal read right after its write still gives the old value). */
  let totalNow = 0;

  const largest = (rows: EntryRow[], m = 0) => rows.reduce((a, r) => Math.max(a, r.alloc), m);
  /** Pages can land in the same tick: each one builds on the pending value, not on the last flushed one. */
  const absorb = (rows: EntryRow[]) => setMaxAlloc((m) => largest(rows, m));

  /** Loads page `p` of the search `g`; it replaces whatever that page showed when it arrives. */
  function fetchPage(g: number, p: number) {
    loading.add(p);
    api
      .page(g, p * PAGE, PAGE)
      .then((rows) => {
        if (g !== gen) return;
        loading.delete(p);
        if (rows.length === 0) return; // a newer search took over on the backend: its reply resets everything
        pages.set(p, rows);
        absorb(rows);
        setVersion((v) => v + 1);
      })
      .catch(() => g === gen && loading.delete(p));
  }

  /**
   * Shows a new reply. A new query starts from scratch; a refresh (`keep`) leaves the other pages on
   * screen and reloads them under the new `gen`, so scrolled rows never blink.
   */
  function show(res: SearchPage, keep: boolean) {
    const old = keep ? [...pages.keys()].filter((p) => p !== 0 && p * PAGE < res.total) : [];
    for (const p of [...pages.keys()]) if (!old.includes(p)) pages.delete(p);
    loading.clear();
    if (res.rows.length) pages.set(0, res.rows);
    let m = 0;
    for (const rows of pages.values()) m = largest(rows, m);
    setMaxAlloc(m);
    // Last, so the rows re-read the pages that are there now.
    setVersion((v) => v + 1);
    for (const p of old) fetchPage(res.gen, p);
  }

  /** `keep`: a refresh of the same query (index changes) keeps the selection and the scroll. */
  async function run(q: string, keep: boolean) {
    const my = ++seq;
    const view = viewOf(q, searchSort());
    // A refresh that overtakes a new query still has to start that query from the top.
    if (!keep) fresh = true;
    if (!q.trim()) {
      gen = 0;
      show({ gen: 0, total: 0, rows: [] }, false);
      totalNow = 0;
      setTotal(0);
      if (!keep) {
        list.setCount(top().length);
        list.setSelected(0);
        if (listEl) listEl.scrollTop = 0;
      }
      setAnswered(view);
      await loadTop(my, keep);
      return;
    }
    // A refresh leaves what is on screen (results or «Nada coincide») until its reply arrives (see `settled`).
    let res: SearchPage;
    try {
      res = await api.search(q, searchSort());
    } catch {
      if (my === seq) setAnswered(view);
      return;
    }
    if (my !== seq || res.gen < gen) return; // a newer search is on its way or already shown
    gen = res.gen;
    keep = keep && !fresh;
    fresh = false;
    show(res, keep);
    totalNow = res.total;
    setTotal(res.total);
    list.setCount(res.total);
    if (keep) list.setSelected(Math.min(list.selected(), Math.max(0, res.total - 1)));
    else {
      list.setSelected(0);
      if (listEl) listEl.scrollTop = 0;
    }
    setAnswered(view);
    // Pages asked for while this refresh was on its way came back empty: ask again for what is on screen.
    if (keep) need(wanted[0], wanted[1]);
  }

  /** The largest files of each local indexed disk, together. A reply that a newer run overtook is dropped. */
  async function loadTop(my: number, keep: boolean) {
    const pages = await Promise.all(
      localLetters().map((l) =>
        api.topFiles(l, TOP).catch(() => [] as EntryRow[]),
      ),
    );
    if (my !== seq) return;
    const rows = mergeTop(pages, TOP);
    setTop(rows);
    list.setCount(rows.length);
    list.setSelected(keep ? Math.min(list.selected(), Math.max(0, rows.length - 1)) : 0);
  }

  /** The last range the list asked for. */
  let wanted: [number, number] = [0, 0];

  function need(from: number, to: number) {
    wanted = [from, to];
    if (!gen) return;
    for (let p = Math.floor(from / PAGE); p * PAGE < Math.min(to, totalNow); p++) if (!pages.has(p) && !loading.has(p)) fetchPage(gen, p);
  }

  /**
   * Refreshes after index changes: one at a time and at most every REFRESH_MS, so a disk that changes
   * all the time (it does) never starves a slow search or the pages that come after it.
   */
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
      await run(query(), true);
    } finally {
      refreshing = false;
    }
    if (dirty) refresh();
  }
  onCleanup(() => clearTimeout(timer));

  const row = (i: number) => {
    version();
    return pages.get(Math.floor(i / PAGE))?.[i % PAGE];
  };
  currentRow.search = () => (!query().trim() ? top()[list.selected()] : total() > 0 ? row(list.selected()) : undefined);
  onCleanup(() => delete currentRow.search);

  // A new query or a new order starts from the top.
  onChange(
    () => [query(), searchSort()] as const,
    ([q]) => void run(q, false),
  );
  // Live changes, or a volume that finished indexing: same query, fresh rows.
  onChange(indexTick, () => void refresh(), { defer: true });
  // A volume's index was replaced: its old ids mean nothing, so the same query runs again, in place (the
  // other volumes' rows and the scroll stay).
  onChange(volumeReset, () => void refresh(), { defer: true });
  // A disk that starts or stops being indexed changes the top 100 (the statuses arrive after the first run).
  onChange(
    () => localLetters().join("|"),
    () => void refresh(),
    { defer: true },
  );

  onSettled(() => ui.searchInput?.focus());

  const filesKnown = () => Object.values(statuses()).reduce((a, s) => a + s.files, 0);
  const stillIndexing = () => localLetters().some((l) => statuses()[l]?.phase !== "ready");

  const addExample = (ex: string) => {
    const q = query().trim();
    setFilter("search", q ? `${q} ${ex}` : ex);
    ui.searchInput?.focus();
  };

  return (
    <div class="tab-body search-tab">
      <Switch>
        <Match when={!query().trim() && top().length > 0}>
          <div class="list-head">
            <span class="list-caption">
              <span>{t("Los {n} archivos más grandes", { n: formatCount(top().length) })}</span>
              <ExampleChoice add={addExample} />
            </span>
            <MarkSummary tab="search" />
          </div>
          <FileList
            ref={(e) => {
              listEl = e;
              ui.list = e;
            }}
            total={top().length}
            row={(i) => top()[i]}
            need={() => {}}
            maxAlloc={top()[0]?.alloc ?? 0}
            selected={list.selected()}
            isMarked={(r) => marks("search").has(r.key)}
            onSelect={(i) => list.setSelected(i)}
            onActivate={() => revealSelected("search")}
          />
        </Match>
        <Match when={!query().trim()}>
          <div class="empty">
            <p class="empty-title">{t("Escribí para buscar en {n} archivos", { n: formatCount(filesKnown()) })}</p>
            <div class="empty-examples">
              <For each={EXAMPLES}>
                {(ex) => (
                  <button class="example" tabindex={-1} onMouseDown={(e) => e.preventDefault()} onClick={() => addExample(ex)}>
                    {ex}
                  </button>
                )}
              </For>
            </div>
          </div>
        </Match>
        <Match when={settled() && total() === 0}>
          <div class="empty">
            <p class="empty-title">{t("Nada coincide con «{q}»", { q: query().trim() })}</p>
            <p class="empty-note">
              {stillIndexing() ? t("Todavía se está analizando el disco: lo que encuentre aparece cuando termine.") : t("Probá con menos palabras o sin filtros.")}
            </p>
          </div>
        </Match>
        <Match when={total() === 0}>
          <div class="empty" />
        </Match>
        <Match when={true}>
          <div class="list-head">
            <span class="list-caption">
              <span>{total() === 1 ? t("1 resultado") : t("{n} resultados", { n: formatCount(total()) })}</span>
              <SortChoice />
            </span>
            <MarkSummary tab="search" />
          </div>
          <FileList
            ref={(e) => {
              listEl = e;
              ui.list = e;
            }}
            total={total()}
            row={row}
            need={need}
            maxAlloc={maxAlloc()}
            selected={list.selected()}
            isMarked={(r) => marks("search").has(r.key)}
            onSelect={(i) => list.setSelected(i)}
            onActivate={() => revealSelected("search")}
          />
        </Match>
      </Switch>
    </div>
  );
}
