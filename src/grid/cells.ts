// How the grid's cells are split between categories, "analyzing" and free space.

/** A category id (0–9), the used space not indexed yet, or free space. */
export type CellKind = number | "analyzing" | "free";

/**
 * Largest remainder method over: the categories from largest to smallest, then
 * `analyzing = max(0, used - indexed)`, then `free = capacity - used` (only `withFree`).
 * The total is `capacity` (or the sum when `!withFree`). Every category with bytes gets at least one
 * cell, taken from whatever holds the most cells. Always returns exactly `cells` items.
 */
export function allocateCells(byCat: number[], capacity: number, used: number, indexed: number, cells: number, withFree: boolean): CellKind[] {
  const n = Math.max(0, Math.floor(cells));
  const items: { kind: CellKind; bytes: number }[] = byCat
    .map((bytes, id) => ({ kind: id as CellKind, bytes: Math.max(0, bytes) }))
    .filter((c) => c.bytes > 0)
    .sort((a, b) => b.bytes - a.bytes || (a.kind as number) - (b.kind as number));
  items.push({ kind: "analyzing", bytes: Math.max(0, used - indexed) });
  const free = { kind: "free" as CellKind, bytes: withFree ? Math.max(0, capacity - used) : 0 };
  items.push(free);

  let sum = items.reduce((a, c) => a + c.bytes, 0);
  // The volume's capacity is the total; when the index runs ahead of the volume's numbers (estimates)
  // the sum wins, and when it falls short the rest is free space.
  if (withFree && capacity > sum) {
    free.bytes += capacity - sum;
    sum = capacity;
  }
  if (sum <= 0) return Array<CellKind>(n).fill("free");

  const quota = items.map((c) => (c.bytes / sum) * n);
  const count = quota.map(Math.floor);
  let left = n - count.reduce((a, b) => a + b, 0);
  const byRemainder = items.map((_, i) => i).sort((a, b) => quota[b] - count[b] - (quota[a] - count[a]) || a - b);
  for (let r = 0; left > 0; r = (r + 1) % byRemainder.length, left--) count[byRemainder[r]]++;

  // Tiny categories still show up: one cell each, taken from the largest holder.
  items.forEach((c, i) => {
    if (typeof c.kind !== "number" || count[i] > 0) return;
    let max = 0;
    count.forEach((v, j) => v > count[max] && (max = j));
    if (count[max] > 1) {
      count[max]--;
      count[i] = 1;
    }
  });

  const out: CellKind[] = [];
  items.forEach((c, i) => {
    for (let k = 0; k < count[i]; k++) out.push(c.kind);
  });
  return out;
}
