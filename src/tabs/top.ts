// Buscar with an empty box: the largest files of every local disk together.
import type { EntryRow } from "../model";

/** The `n` largest of several lists (each one a disk's largest files), from the heaviest. */
export function mergeTop(pages: EntryRow[][], n: number): EntryRow[] {
  return pages
    .flat()
    .sort((a, b) => b.alloc - a.alloc)
    .slice(0, n);
}
