import { createMemo, For } from "solid-js";
import { CATEGORIES } from "./categories";
import { formatSize } from "./format";
import { bytesOf, colorOf, labelOf, type GridData } from "./grid/Grid";
import type { CellKind } from "./grid/cells";

/**
 * Totals under the grid, in the grid's order. A click on a category toggles `tipo:` in the top box;
 * while some category is filtered the others fade.
 */
export function Legend(props: { data: GridData; active: (cat: number) => boolean; onPick: (cat: number) => void }) {
  const items = createMemo(() => {
    const d = props.data;
    const kinds: CellKind[] = CATEGORIES.filter((c) => (d.byCat[c.id] ?? 0) > 0)
      .sort((a, b) => d.byCat[b.id] - d.byCat[a.id] || a.id - b.id)
      .map((c) => c.id);
    if (bytesOf("analyzing", d) > 0) kinds.push("analyzing");
    if (d.withFree) kinds.push("free");
    return kinds;
  });
  const anyActive = createMemo(() => CATEGORIES.some((c) => props.active(c.id)));

  return (
    <div class="legend">
      <For each={items()}>
        {(kind) => {
          const cat = typeof kind === "number" ? kind : null;
          return (
            <button
              class="legend-item"
              classList={{ static: cat === null, faded: anyActive() && (cat === null || !props.active(cat)) }}
              tabIndex={-1}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => cat !== null && props.onPick(cat)}
            >
              <span class="swatch" style={{ "background-color": colorOf(kind) }} />
              <span class="legend-label">{labelOf(kind, props.data.scanning)}</span>
              <span class="legend-size">{formatSize(bytesOf(kind, props.data))}</span>
            </button>
          );
        }}
      </For>
    </div>
  );
}
