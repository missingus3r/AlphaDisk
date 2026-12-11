import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { onChange } from "../reactive";
import { category, FOLDER_ICON } from "../categories";
import { abbreviatePath, formatCount, formatRelative, formatSize } from "../format";
import { locale, t } from "../i18n";
import type { EntryRow, TabId } from "../model";
import { clearMarks, home, marks } from "../store";

/** Row height and rows rendered beyond the visible ones, above and below. */
export const ROW_H = 56;
const OVERSCAN = 10;
/** Rows asked for ahead of the last rendered one, so the next page is there before it is needed. */
const PREFETCH = 100;

/** A group header shown in place of a row (text already translated). */
export interface GroupHead {
  label: string;
  /** Color of the dot before the label (category groups). */
  color?: string;
  count: number;
  bytes: number;
}

export interface FileListProps {
  total: number;
  /** Row `i`, or undefined while its page is loading. */
  row: (i: number) => EntryRow | undefined;
  /** Asks the owner to load rows `from..to` (it ignores what it has or is loading). */
  need: (from: number, to: number) => void;
  /** Rows that are group headers instead of files (their `row(i)` is undefined). */
  head?: (i: number) => GroupHead | undefined;
  /** The bar of each row is proportional to this. */
  maxAlloc: number;
  selected: number;
  onSelect: (i: number) => void;
  onActivate?: (i: number) => void;
  /** Second line of a row in place of its folder (Carpetas shows each one's share of the folder). */
  subtitle?: (r: EntryRow) => string;
  /** Rows marked with space (shown with a dot); Supr acts on them. */
  isMarked?: (r: EntryRow) => boolean;
}

function Row(props: {
  top: number;
  subtitle?: (r: EntryRow) => string;
  row: EntryRow | undefined;
  head?: GroupHead;
  maxAlloc: number;
  selected: boolean;
  marked: boolean;
  onSelect: () => void;
  onActivate: () => void;
}) {
  return (
    <div
      class={["row", { selected: props.selected, marked: props.marked, deleted: !!props.row?.deleted, pending: !props.row && !props.head, "group-head": !!props.head }]}
      style={{ transform: `translateY(${props.top}px)` }}
      onMouseDown={props.onSelect}
      onDblClick={props.onActivate}
    >
      <Show when={props.head}>
        {(h) => (
          <>
            <span class="group-dot" style={{ "background-color": h().color ?? "transparent" }} />
            <div class="group-label">{h().label}</div>
            <div class="group-count">{t("{n} archivos", { n: formatCount(h().count) })}</div>
            <div class="group-size">{formatSize(h().bytes)}</div>
          </>
        )}
      </Show>
      <Show when={props.row}>
        {(r) => {
          const cat = () => category(r().cat);
          const pct = () => (props.maxAlloc > 0 ? Math.max(0.5, Math.min(100, (r().alloc / props.maxAlloc) * 100)) : 0);
          const fullDate = () => (r().mtime > 0 ? new Date(r().mtime * 1000).toLocaleString(locale()) : "");
          return (
            <>
              <Show when={props.marked}>
                <span class="row-mark" role="img" aria-label={t("Marcado")} />
              </Show>
              <svg class="row-icon" viewBox="0 0 16 16" width="16" height="16" style={{ color: cat().color }} aria-hidden="true">
                <path d={r().isDir ? FOLDER_ICON : cat().icon} />
              </svg>
              <div class="row-main">
                <div class="row-title">
                  <span class="row-name">{r().name}</span>
                  <span class="row-tag" style={{ color: r().isDir ? undefined : cat().color }}>
                    {r().isDir ? t("Carpeta") : t(cat().tag)}
                  </span>
                  <Show when={r().cloud}>
                    <span class="row-tag drive">{t("Drive")}</span>
                  </Show>
                </div>
                <div class="row-path">{props.subtitle ? props.subtitle(r()) : abbreviatePath(r().dir, home())}</div>
                <div class="row-bar" style={{ width: `${pct()}%`, "background-color": cat().color }} />
              </div>
              <div class="row-date" title={fullDate()}>
                {r().mtime > 0 ? formatRelative(r().mtime, Date.now() / 1000) : ""}
              </div>
              <div class="row-size" title={r().size !== r().alloc ? t("Tamaño real: {size}", { size: formatSize(r().size) }) : undefined}>
                {formatSize(r().alloc)}
              </div>
            </>
          );
        }}
      </Show>
    </div>
  );
}

/**
 * Pixels of scroll space at most. Chromium caps an element's height near 33,5 M px (about 600 k rows):
 * taller lists get this much scroll space and map it proportionally onto the rows.
 */
const MAX_SPACE = 16_000_000;

/**
 * Virtualized list: only the visible rows plus 10 above and below exist, each 56 px tall. It asks the
 * owner for rows ahead of the end while scrolling and keeps the selected row in view.
 */
export function FileList(props: FileListProps & { ref?: (el: HTMLDivElement) => void }) {
  let el!: HTMLDivElement;
  const [scrollTop, setScrollTop] = createSignal(0);
  const [height, setHeight] = createSignal(0);

  onSettled(() => {
    setHeight(el.clientHeight);
    const ro = new ResizeObserver(() => setHeight(el.clientHeight));
    ro.observe(el);
    return () => ro.disconnect();
  });

  const fullH = () => props.total * ROW_H;
  const spaceH = () => Math.min(fullH(), MAX_SPACE);
  /** Content pixels per scroll pixel: 1 unless the list is taller than MAX_SPACE. */
  const ratio = () => (fullH() <= spaceH() ? 1 : (fullH() - height()) / Math.max(1, spaceH() - height()));
  /** Content offset shown at the top of the viewport. */
  const offset = createMemo(() => scrollTop() * ratio());
  /** Rows sit in scroll space: shifted so that row i shows at i * ROW_H - offset in the viewport. */
  const shift = createMemo(() => scrollTop() - offset());

  const range = createMemo(() => {
    const first = Math.max(0, Math.floor(offset() / ROW_H) - OVERSCAN);
    const last = Math.min(props.total, Math.ceil((offset() + height()) / ROW_H) + OVERSCAN);
    return [first, Math.max(first, last)] as const;
  });
  const indices = createMemo(() => {
    const [a, b] = range();
    return Array.from({ length: b - a }, (_, k) => a + k);
  });

  onChange(
    () => [range(), props.total, props.need] as const,
    ([[a, b], total, need]) => {
      if (total > 0) need(a, Math.min(total, b + PREFETCH));
    },
  );

  // Keep the selection in view when the keyboard moves it.
  // Only the selection is tracked: the scroll position and ratio are read when it moves (the apply half tracks nothing).
  onChange(
    () => props.selected,
    (sel) => {
      const top = sel * ROW_H;
      const off = offset();
      const h = el.clientHeight;
      let want = off;
      if (top < off) want = top;
      else if (top + ROW_H > off + h) want = top + ROW_H - h;
      // One scroll pixel can be several content pixels: round towards keeping the row whole.
      if (want > off) el.scrollTop = Math.ceil(want / ratio());
      else if (want < off) el.scrollTop = Math.floor(want / ratio());
    },
    { defer: true },
  );

  return (
    <div
      class="list"
      tabindex={0}
      ref={(e) => {
        el = e;
        props.ref?.(e);
      }}
      onScroll={() => setScrollTop(el.scrollTop)}
    >
      <div class="list-space" style={{ height: `${spaceH()}px` }}>
        <For each={indices()}>
          {(i) => (
            <Row
              top={i * ROW_H + shift()}
              row={props.row(i)}
              head={props.head?.(i)}
              subtitle={props.subtitle}
              maxAlloc={props.maxAlloc}
              selected={props.selected === i}
              marked={(() => {
                const r = props.row(i);
                return !!r && !!props.isMarked?.(r);
              })()}
              onSelect={() => props.onSelect(i)}
              onActivate={() => props.onActivate?.(i)}
            />
          )}
        </For>
      </div>
    </div>
  );
}

/** In a list's head: how many rows of `tab` are marked and how much they take, and a way to unmark them all. */
export function MarkSummary(props: { tab: TabId }) {
  const all = () => [...marks(props.tab).values()];
  const bytes = () => all().reduce((a, m) => a + m.alloc, 0);
  return (
    <Show when={all().length > 0}>
      <span class="marks-note">
        <span class="mark-dot" />
        <span>
          {all().length === 1
            ? t("1 marcado ({size})", { size: formatSize(bytes()) })
            : t("{n} marcados ({size})", { n: formatCount(all().length), size: formatSize(bytes()) })}
        </span>
        <button class="text-btn" tabindex={-1} onMouseDown={(e) => e.preventDefault()} onClick={() => clearMarks(props.tab)}>
          {t("Desmarcar")}
        </button>
      </span>
    </Show>
  );
}
