// Grouping of a list of rows («c» in Grandes): by category or by containing folder.
import { category } from "../categories";
import type { EntryRow } from "../model";

export type GroupMode = "none" | "category" | "folder";

export interface Group {
  key: string;
  /** Spanish label (category) or the folder path: shown through `t()` / `abbreviatePath` by the view. */
  label: string;
  /** Allocated bytes of its rows. */
  bytes: number;
  rows: EntryRow[];
}

const ORDER: GroupMode[] = ["none", "category", "folder"];

/** `c` cycles none → category → folder → none. */
export const nextGroupMode = (m: GroupMode): GroupMode => ORDER[(ORDER.indexOf(m) + 1) % ORDER.length];

/** Groups from the biggest to the smallest; inside a group the rows keep the order they came in. */
export function groupRows(rows: EntryRow[], mode: GroupMode): Group[] {
  if (rows.length === 0) return [];
  if (mode === "none") return [{ key: "", label: "", bytes: rows.reduce((a, r) => a + r.alloc, 0), rows }];
  const groups = new Map<string, Group>();
  for (const r of rows) {
    const key = mode === "category" ? String(r.cat) : r.dir;
    let g = groups.get(key);
    if (!g) {
      g = { key, label: mode === "category" ? category(r.cat).label : r.dir, bytes: 0, rows: [] };
      groups.set(key, g);
    }
    g.bytes += r.alloc;
    g.rows.push(r);
  }
  // Array.sort is stable: groups of equal size keep the order of their first row.
  return [...groups.values()].sort((a, b) => b.bytes - a.bytes);
}
