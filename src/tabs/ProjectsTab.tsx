import { joinPath } from "../platform";
import { createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { onChange } from "../reactive";
import { itemOf, recycleHeavy, revealSelected } from "../actions";
import * as api from "../api";
import { category } from "../categories";
import { abbreviatePath, formatCount, formatRelative, formatSize } from "../format";
import { t } from "../i18n";
import type { EntryRow, HeavyRow, ProjectRow } from "../model";
import { activators, currentRow, filter, headerLetter, home, indexTick, lists, recyclers, resetsHeader, statuses, ui, volumeReset } from "../store";
import { toast } from "../widgets/toast";

/** Detection reruns on the whole index: refresh a little slower than the plain lists. */
const REFRESH_MS = 4000;
const PROJECT_H = 56;
const HEAVY_H = 32;
const OVERSCAN = 8;
/** Markers shown after a project's name. */
const TAG_MARKERS = 3;

/** A visible line: a project, or one of its heavy folders (shown when the project is open). */
type Line = { kind: "project"; p: ProjectRow } | { kind: "heavy"; p: ProjectRow; h: HeavyRow };

/**
 * Proyectos: code projects (a folder with `.git`, `package.json`, `Cargo.toml`…) with how much their
 * dependencies and builds weigh, from the heaviest. Enter opens a project to list those folders;
 * Supr sends a project's heavy folders (or just the selected one) to the Recycle Bin.
 */
export function ProjectsTab() {
  const list = lists.projects;
  const [data, setData] = createSignal<ProjectRow[]>([]);
  const [open, setOpen] = createSignal<Set<number>>(new Set());
  const [loaded, setLoaded] = createSignal(false);
  const [scrollTop, setScrollTop] = createSignal(0);
  const [height, setHeight] = createSignal(0);
  let seq = 0;
  let el: HTMLDivElement | undefined;

  async function load() {
    const my = ++seq;
    const l = headerLetter();
    if (!l) {
      setData([]);
      setLoaded(true);
      return;
    }
    try {
      const res = await api.projects(l, filter("projects"));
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

  onChange(
    () => [headerLetter(), filter("projects").trim()],
    () => void load(),
  );
  onChange(indexTick, () => void refresh(), { defer: true });
  onChange(
    volumeReset,
    (r) => {
      if (!resetsHeader(r)) return;
      // The open projects are kept by id, and the ids of a replaced index are other folders.
      setOpen(new Set<number>());
      void load();
    },
    { defer: true },
  );

  const lines = createMemo<Line[]>(() => {
    const out: Line[] = [];
    for (const p of data()) {
      out.push({ kind: "project", p });
      if (open().has(p.row.id)) for (const h of p.heavy) out.push({ kind: "heavy", p, h });
    }
    return out;
  });
  const heightOf = (ln: Line) => (ln.kind === "project" ? PROJECT_H : HEAVY_H);
  /** Top of each line and the total height. */
  const layout = createMemo(() => {
    const tops: number[] = [];
    let y = 0;
    for (const ln of lines()) {
      tops.push(y);
      y += heightOf(ln);
    }
    return { tops, total: y };
  });
  /** First line whose bottom is below `y`. */
  const lineAt = (y: number) => {
    const { tops } = layout();
    let lo = 0;
    let hi = tops.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (tops[mid] + heightOf(lines()[mid]) <= y) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  };
  /** The lines to draw: the visible ones plus a few around. A new list gives new objects, so rows redraw with their data. */
  const visible = createMemo(() => {
    const a = Math.max(0, lineAt(scrollTop()) - OVERSCAN);
    const b = Math.min(lines().length, lineAt(scrollTop() + height()) + 1 + OVERSCAN);
    const out: { i: number; line: Line; top: number }[] = [];
    for (let i = a; i < b; i++) out.push({ i, line: lines()[i], top: layout().tops[i] });
    return out;
  });

  // The list only exists while there are projects: measure it when it appears.
  let ro: ResizeObserver | undefined;
  function attach(e: HTMLDivElement) {
    el = e;
    ui.list = e;
    ro?.disconnect();
    setHeight(e.clientHeight);
    ro = new ResizeObserver(() => setHeight(e.clientHeight));
    ro.observe(e);
  }
  onCleanup(() => ro?.disconnect());

  // The keyboard's row count follows the lines; a selection past the end moves to the last one.
  onChange(
    () => lines().length,
    (n) => {
      list.setCount(n);
      if (list.selected() >= n) list.setSelected(Math.max(0, n - 1));
    },
  );

  // Keep the selected line in view when the keyboard moves it (the layout is read then, not tracked).
  onChange(
    () => list.selected(),
    (i) => {
      const top = layout().tops[i];
      const ln = lines()[i];
      if (top === undefined || !ln || !el) return;
      if (top < el.scrollTop) el.scrollTop = top;
      else if (top + heightOf(ln) > el.scrollTop + el.clientHeight) el.scrollTop = top + heightOf(ln) - el.clientHeight;
    },
    { defer: true },
  );

  function toggle(id: number) {
    setOpen((prev) => {
      const s = new Set(prev);
      if (!s.delete(id)) s.add(id);
      return s;
    });
  }

  const current = () => lines()[list.selected()];
  /** Name shown for a heavy folder out of its project: «AlphaTerm\node_modules». */
  const heavyItem = (p: ProjectRow, h: HeavyRow) => ({ ...itemOf(h.row), name: joinPath(p.row.name, h.row.name) });

  function activate(i: number) {
    const ln = lines()[i];
    if (!ln) return;
    if (ln.kind === "project") {
      if (ln.p.heavy.length) toggle(ln.p.row.id);
    } else revealSelected("projects");
  }
  function recycle() {
    const ln = current();
    if (!ln) return;
    if (ln.kind === "heavy") {
      if (ln.h.row.deleted) return void toast(t("Ya no existe: se borró o se movió."), { kind: "error" });
      void recycleHeavy([heavyItem(ln.p, ln.h)], [ln.h.hint]);
      return;
    }
    const live = ln.p.heavy.filter((h) => !h.row.deleted);
    if (!live.length) return void toast(t("«{name}» no tiene carpetas de dependencias para mandar a la papelera.", { name: ln.p.row.name }), { kind: "error" });
    void recycleHeavy(
      live.map((h) => heavyItem(ln.p, h)),
      live.map((h) => h.hint),
    );
  }
  activators.projects = () => activate(list.selected());
  recyclers.projects = recycle;
  currentRow.projects = (): EntryRow | undefined => {
    const ln = current();
    return ln ? (ln.kind === "project" ? ln.p.row : ln.h.row) : undefined;
  };
  onCleanup(() => {
    delete activators.projects;
    delete recyclers.projects;
    delete currentRow.projects;
  });

  const q = () => filter("projects").trim();
  const indexing = () => Object.values(statuses()).some((s) => s.phase !== "ready" && s.phase !== "error");
  // The bar follows the total on the right, the order of the list (largest first).
  const maxAlloc = () => data().reduce((m, p) => Math.max(m, p.row.alloc), 0);
  const totalHeavy = () => data().reduce((a, p) => a + p.heavyAlloc, 0);
  const caption = () => (data().length === 1 ? t("1 proyecto") : t("{n} proyectos", { n: formatCount(data().length) }));
  const color = category(3).color;

  return (
    <div class="tab-body projects-tab">
      <Show
        when={data().length > 0}
        fallback={
          <div class="empty">
            <Show when={loaded()}>
              <p class="empty-title">{q() ? t("Nada coincide con «{q}»", { q: q() }) : t("No se encontraron proyectos")}</p>
              <p class="empty-note">
                {indexing()
                  ? t("Todavía se está analizando el disco: lo que encuentre aparece cuando termine.")
                  : q()
                    ? t("Probá con menos palabras o sin filtros.")
                    : t("Un proyecto es una carpeta con .git, package.json, Cargo.toml, pyproject.toml, go.mod y similares.")}
              </p>
            </Show>
          </div>
        }
      >
        <div class="list-head">
          <span>{caption()}</span>
          <span>{t("{size} en dependencias y builds", { size: formatSize(totalHeavy()) })}</span>
        </div>
        <div
          class="list"
          tabindex={0}
          ref={attach}
          onScroll={(ev) => setScrollTop(ev.currentTarget.scrollTop)}
        >
          <div class="list-space" style={{ height: `${layout().total}px` }}>
            <For each={visible()}>
              {(v) => {
                const i = v.i;
                const style = { transform: `translateY(${v.top}px)` };
                if (v.line.kind === "heavy") {
                  const { p, h } = v.line;
                  return (
                    <div
                      class={["row proj-heavy", { selected: list.selected() === i, deleted: h.row.deleted }]}
                      style={style}
                      onMouseDown={() => list.setSelected(i)}
                      onDblClick={() => activate(i)}
                    >
                      <span />
                      <div class="heavy-main">
                        <span class="heavy-name">{h.row.name}</span>
                        <span class="heavy-hint">{h.hint}</span>
                      </div>
                      <div class="heavy-size" title={p.row.name}>
                        {formatSize(h.row.alloc)}
                      </div>
                      <div />
                      <div />
                    </div>
                  );
                }
                const p = v.line.p;
                const r = p.row;
                const pct = () => (maxAlloc() > 0 ? Math.max(0.5, (r.alloc / maxAlloc()) * 100) : 0);
                return (
                  <div
                    class={["row proj", { selected: list.selected() === i, open: open().has(r.id), deleted: r.deleted }]}
                    style={style}
                    onMouseDown={() => list.setSelected(i)}
                    onClick={() => activate(i)}
                  >
                    <svg class={["type-chev proj-chev", { none: !p.heavy.length }]} viewBox="0 0 10 10" width="9" height="9" aria-hidden="true">
                      <path d="M3 2l3.5 3L3 8" />
                    </svg>
                    <div class="row-main">
                      <div class="row-title">
                        <span class="row-name">{r.name}</span>
                        <span class="row-tag">{p.markers.slice(0, TAG_MARKERS).join(" · ")}</span>
                      </div>
                      <div class="row-path">{abbreviatePath(r.dir, home())}</div>
                      <div class="row-bar" style={{ width: `${pct()}%`, "background-color": color }} />
                    </div>
                    <div class={["proj-deps", { none: p.heavyAlloc === 0 }]}>
                      {p.heavyAlloc > 0 ? t("dependencias {size}", { size: formatSize(p.heavyAlloc) }) : t("sin dependencias")}
                    </div>
                    <div class="row-date" title={p.lastActivity > 0 ? new Date(p.lastActivity * 1000).toLocaleString() : undefined}>
                      {p.lastActivity > 0 ? formatRelative(p.lastActivity, Date.now() / 1000) : ""}
                    </div>
                    <div class="row-size">{formatSize(r.alloc)}</div>
                  </div>
                );
              }}
            </For>
          </div>
        </div>
      </Show>
    </div>
  );
}
