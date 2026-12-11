import { createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { onChange } from "../reactive";
import * as api from "../api";
import { category, CATEGORIES } from "../categories";
import { formatCount, formatSize } from "../format";
import { t } from "../i18n";
import { NO_EXT, OTHER_EXTS, type CatTotal } from "../model";
import { activators, filter, headerLetter, indexTick, lists, resetsHeader, setFilter, setTab, ui, volumeReset } from "../store";

const REFRESH_MS = 1500;

/** A visible line: a category, or one of its extensions. */
type Line = { kind: "cat"; cat: CatTotal } | { kind: "ext"; cat: CatTotal; ext: CatTotal["exts"][number] };

/** `tipo:` words pick categories; any other word must be part of an extension. */
function parseFilter(text: string): { cats: Set<number>; words: string[] } {
  const cats = new Set<number>();
  const words: string[] = [];
  for (const w of text.toLowerCase().split(/\s+/).filter(Boolean)) {
    if (w.startsWith("tipo:")) {
      const c = CATEGORIES.find((x) => x.query === w.slice(5));
      if (c) cats.add(c.id);
    } else words.push(w.replace(/^\./, ""));
  }
  return { cats, words };
}

/**
 * Tipos: bytes per category with a bar, largest first. A click (or Enter) opens the extensions of a
 * category; on an extension it goes to Buscar with `ext:x`. The top box narrows the list: `tipo:` words
 * pick categories and other words match extensions.
 */
export function TypesTab() {
  const list = lists.types;
  const [data, setData] = createSignal<CatTotal[]>([]);
  const [open, setOpen] = createSignal<Set<number>>(new Set());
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
    try {
      const res = await api.types(l);
      if (my === seq) {
        setData(res);
        setLoaded(true);
      }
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

  onChange(headerLetter, () => void load());
  onChange(indexTick, () => void refresh(), { defer: true });
  onChange(volumeReset, (r) => void (resetsHeader(r) && load()), { defer: true });

  const parsed = createMemo(() => parseFilter(filter("types")));
  /** Categories (and, with extension words, only their matching extensions) that pass the box. */
  const shown = createMemo(() => {
    const { cats, words } = parsed();
    const out: CatTotal[] = [];
    for (const c of data()) {
      if (cats.size && !cats.has(c.cat)) continue;
      if (!words.length) {
        out.push(c);
        continue;
      }
      const exts = c.exts.filter((e) => words.every((w) => e.ext.includes(w)));
      if (exts.length) out.push({ ...c, exts, bytes: exts.reduce((a, e) => a + e.bytes, 0), files: exts.reduce((a, e) => a + e.files, 0) });
    }
    return out;
  });
  const searching = () => parsed().words.length > 0;
  const lines = createMemo<Line[]>(() => {
    const out: Line[] = [];
    for (const cat of shown()) {
      out.push({ kind: "cat", cat });
      if (searching() || open().has(cat.cat)) for (const ext of cat.exts) out.push({ kind: "ext", cat, ext });
    }
    return out;
  });
  const maxCat = () => shown().reduce((m, c) => Math.max(m, c.bytes), 0);
  const totalBytes = () => shown().reduce((a, c) => a + c.bytes, 0);

  // The keyboard's row count follows the lines; a selection past the end moves to the last one.
  onChange(
    () => lines().length,
    (n) => {
      list.setCount(n);
      if (list.selected() >= n) list.setSelected(Math.max(0, n - 1));
    },
  );

  function toggle(cat: number) {
    setOpen((prev) => {
      const s = new Set(prev);
      if (!s.delete(cat)) s.add(cat);
      return s;
    });
  }

  function activate(i: number) {
    const ln = lines()[i];
    if (!ln) return;
    if (ln.kind === "cat") return toggle(ln.cat.cat);
    // Extensions go to Buscar; the two catch-all labels have no `ext:` to ask for, so they search the category.
    setFilter("search", ln.ext.ext === NO_EXT || ln.ext.ext === OTHER_EXTS ? `tipo:${category(ln.cat.cat).query}` : `ext:${ln.ext.ext}`);
    setTab("search");
  }
  activators.types = () => activate(list.selected());
  onCleanup(() => {
    if (activators.types) delete activators.types;
  });

  // Keep the selected line in view when the keyboard moves it.
  onChange(
    () => list.selected(),
    (i) => body?.querySelector<HTMLElement>(`[data-i="${i}"]`)?.scrollIntoView({ block: "nearest" }),
    { defer: true },
  );

  return (
    <div class="tab-body types-tab">
      <Show
        when={lines().length > 0}
        fallback={
          <div class="empty">
            <Show when={loaded()}>
              <p class="empty-title">{filter("types").trim() ? t("Nada coincide con «{q}»", { q: filter("types").trim() }) : t("Todavía no hay archivos para mostrar")}</p>
            </Show>
          </div>
        }
      >
        <div
          class="types"
          tabindex={0}
          ref={(e) => {
            body = e;
            ui.list = e;
          }}
        >
          <For each={lines()}>
            {(ln, i) => {
              const cat = () => category(ln.cat.cat);
              const pct = () => {
                const b = ln.kind === "cat" ? ln.cat.bytes : ln.ext.bytes;
                const base = ln.kind === "cat" ? maxCat() : ln.cat.bytes;
                return base > 0 ? Math.max(0.6, (b / base) * 100) : 0;
              };
              return (
                <div
                  class={["type-row", { ext: ln.kind === "ext", selected: list.selected() === i(), open: ln.kind === "cat" && (searching() || open().has(ln.cat.cat)) }]}
                  data-i={i()}
                  onMouseDown={() => list.setSelected(i())}
                  onClick={() => activate(i())}
                >
                  <svg class="type-chev" viewBox="0 0 10 10" width="9" height="9" aria-hidden="true">
                    <path d="M3 2l3.5 3L3 8" />
                  </svg>
                  <div class="type-label">
                    <span class="type-name">{ln.kind === "cat" ? t(cat().label) : ln.ext.ext === NO_EXT || ln.ext.ext === OTHER_EXTS ? t(ln.ext.ext) : `.${ln.ext.ext}`}</span>
                    <Show when={ln.kind === "cat"}>
                      <span class="type-share">{`${Math.round((ln.cat.bytes / Math.max(1, totalBytes())) * 100)} %`}</span>
                    </Show>
                  </div>
                  <div class="type-bar">
                    <div style={{ width: `${pct()}%`, "background-color": cat().color }} />
                  </div>
                  <div class="type-files">{t("{n} archivos", { n: formatCount(ln.kind === "cat" ? ln.cat.files : ln.ext.files) })}</div>
                  <div class="type-size">{formatSize(ln.kind === "cat" ? ln.cat.bytes : ln.ext.bytes)}</div>
                </div>
              );
            }}
          </For>
        </div>
      </Show>
    </div>
  );
}
