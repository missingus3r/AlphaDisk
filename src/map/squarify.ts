// The squarified treemap layout (Bruls, Huizing and van Wijk, 2000): blocks with areas proportional to their
// sizes, as close to square as it gets, filling a rectangle.

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** The worst aspect ratio of a row of `areas` (summing `sum`) laid along a side of length `side`. */
function worst(sum: number, min: number, max: number, side: number): number {
  const s2 = side * side;
  return Math.max((s2 * max) / (sum * sum), (sum * sum) / (s2 * min));
}

/**
 * Rectangles for `sizes` inside `r`, one per size and in the same order. The largest go first; a size of 0 (or a
 * rectangle with no room) gets an empty rectangle.
 */
export function squarify(sizes: number[], r: Rect): Rect[] {
  const out: Rect[] = sizes.map(() => ({ x: r.x, y: r.y, w: 0, h: 0 }));
  const total = sizes.reduce((a, s) => a + (s > 0 ? s : 0), 0);
  if (total <= 0 || r.w <= 0 || r.h <= 0) return out;
  const scale = (r.w * r.h) / total;
  const order = sizes
    .map((_, i) => i)
    .filter((i) => sizes[i] > 0)
    .sort((a, b) => sizes[b] - sizes[a]);

  let { x, y, w, h } = r;
  let row: number[] = [];
  let sum = 0;
  let min = Infinity;
  let max = 0;

  /** Lays the row along the short side of what is left and takes that strip away. */
  const flush = () => {
    if (!row.length) return;
    if (w >= h) {
      // A column on the left, as wide as the row's area over the height.
      const cw = Math.min(w, sum / h);
      let cy = y;
      row.forEach((i, k) => {
        const ih = k === row.length - 1 ? y + h - cy : (sizes[i] * scale) / cw;
        out[i] = { x, y: cy, w: cw, h: ih };
        cy += ih;
      });
      x += cw;
      w -= cw;
    } else {
      // A row on top, as tall as the row's area over the width.
      const rh = Math.min(h, sum / w);
      let cx = x;
      row.forEach((i, k) => {
        const iw = k === row.length - 1 ? x + w - cx : (sizes[i] * scale) / rh;
        out[i] = { x: cx, y, w: iw, h: rh };
        cx += iw;
      });
      y += rh;
      h -= rh;
    }
    row = [];
    sum = 0;
    min = Infinity;
    max = 0;
  };

  for (const i of order) {
    const a = sizes[i] * scale;
    const side = Math.min(w, h);
    // A block joins the row while that does not make the row's worst block less square.
    if (row.length && worst(sum + a, Math.min(min, a), Math.max(max, a), side) > worst(sum, min, max, side)) flush();
    row.push(i);
    sum += a;
    min = Math.min(min, a);
    max = Math.max(max, a);
  }
  flush();
  return out;
}
