import { createMemo, createSignal, Index, onCleanup, onMount, Show } from "solid-js";
import { ANALYZING_COLOR, category, FREE_COLOR } from "../categories";
import { formatSize } from "../format";
import { t } from "../i18n";
import { allocateCells, type CellKind } from "./cells";

const ROWS = 7;
const GAP = 3;

/** 7 rows; columns follow the width (about 14 px each), between 40 and 70. */
export const columnsFor = (width: number): number => Math.min(70, Math.max(40, Math.floor(width / 14)));

export interface GridData {
  byCat: number[];
  capacity: number;
  used: number;
  indexed: number;
  withFree: boolean;
  /** Indexing is running: the used space not indexed yet is «Analizando» and shines. Once done, what is
   * left (folders the walk could not read, estimates) is «Sin indexar» and stays still. */
  scanning: boolean;
}

export const colorOf = (kind: CellKind): string => (kind === "analyzing" ? ANALYZING_COLOR : kind === "free" ? FREE_COLOR : category(kind).color);

export const labelOf = (kind: CellKind, scanning: boolean): string =>
  kind === "analyzing" ? (scanning ? t("Analizando") : t("Sin indexar")) : kind === "free" ? t("Libre") : t(category(kind).label);

/** Bytes behind a cell kind: the category total, the used space not indexed yet, or free space. */
export function bytesOf(kind: CellKind, d: GridData): number {
  if (kind === "analyzing") return Math.max(0, d.used - d.indexed);
  if (kind === "free") return Math.max(0, d.capacity - d.used);
  return d.byCat[kind] ?? 0;
}

/**
 * The colored waffle: one div per cell, filled column by column. Cells change color with a short
 * transition; the "analyzing" ones carry a shine that travels across the columns.
 */
export function Grid(props: { data: GridData; onPick: (cat: number) => void }) {
  let wrap!: HTMLDivElement;
  const [width, setWidth] = createSignal(0);
  const [hover, setHover] = createSignal<{ kind: CellKind; x: number; y: number } | null>(null);

  onMount(() => {
    setWidth(wrap.clientWidth);
    const ro = new ResizeObserver(() => setWidth(wrap.clientWidth));
    ro.observe(wrap);
    onCleanup(() => ro.disconnect());
  });

  const cols = createMemo(() => columnsFor(width() || 980));
  // Square cells up to 16 px; wider windows stretch them sideways instead of making the grid taller.
  const cellH = createMemo(() => Math.max(8, Math.min(16, (width() + GAP) / cols() - GAP)));
  const cells = createMemo(() => {
    const d = props.data;
    return allocateCells(d.byCat, d.capacity, d.used, d.indexed, cols() * ROWS, d.withFree);
  });

  const cellAt = (e: MouseEvent): { kind: CellKind; el: HTMLElement } | null => {
    const el = (e.target as HTMLElement).closest<HTMLElement>(".cell");
    const i = el ? Number(el.dataset.i) : NaN;
    return el && Number.isFinite(i) && i < cells().length ? { kind: cells()[i], el } : null;
  };

  const onMove = (e: MouseEvent) => {
    const c = cellAt(e);
    if (!c) return setHover(null);
    const x = Math.min(Math.max(c.el.offsetLeft + c.el.offsetWidth / 2, 80), wrap.clientWidth - 80);
    setHover({ kind: c.kind, x, y: c.el.offsetTop });
  };

  return (
    <div class="grid-wrap" ref={wrap}>
      <div
        class="grid"
        style={{ "grid-template-columns": `repeat(${cols()}, 1fr)`, "grid-template-rows": `repeat(${ROWS}, ${cellH()}px)`, gap: `${GAP}px` }}
        onMouseMove={onMove}
        onMouseLeave={() => setHover(null)}
        onClick={(e) => {
          const c = cellAt(e);
          if (c && typeof c.kind === "number") props.onPick(c.kind);
        }}
      >
        <Index each={cells()}>
          {(kind, i) => (
            <div
              class="cell"
              classList={{ analyzing: kind() === "analyzing" && props.data.scanning, pickable: typeof kind() === "number" }}
              data-i={i}
              style={{ "background-color": colorOf(kind()), "--col": Math.floor(i / ROWS) }}
            />
          )}
        </Index>
      </div>
      <Show when={hover()}>
        {(h) => (
          <div class="tip" style={{ left: `${h().x}px`, top: `${h().y}px` }}>
            <span class="tip-swatch" style={{ "background-color": colorOf(h().kind) }} />
            {labelOf(h().kind, props.data.scanning)}
            <span class="tip-size">{formatSize(bytesOf(h().kind, props.data))}</span>
          </div>
        )}
      </Show>
    </div>
  );
}
