// Where each block of the Mapa goes: the folder shown fills the canvas, an open folder keeps a title strip on top
// and its children inside, and a folder too small to show anything inside is drawn whole.
import type { MapNode } from "../model";
import { squarify, type Rect } from "./squarify";

/** Height of a folder's title strip. */
export const HEAD = 17;
/** A folder smaller than this is drawn as one block (no room for its title and its children). */
const OPEN_W = 44;
const OPEN_H = HEAD + 18;
/** Space between a folder's edge and its children (the strip covers the top). */
const PAD = 1;

/** A block on the canvas: `node` is its position in the node list, `depth` 0 for the children of the folder shown. */
export interface Box extends Rect {
  node: number;
  depth: number;
  /** An open folder: title strip on top, children inside. */
  head: boolean;
}

/** The boxes of `nodes` (see `MapPage`) inside `r`, parents before their children. Blocks under a pixel are left out. */
export function layoutMap(nodes: MapNode[], r: Rect): Box[] {
  const kids: number[][] = nodes.map(() => []);
  nodes.forEach((n, i) => {
    if (n.parent >= 0 && n.parent < nodes.length) kids[n.parent].push(i);
  });
  const out: Box[] = [];

  const fill = (parent: number, inner: Rect, depth: number) => {
    const ks = kids[parent];
    const rects = squarify(
      ks.map((k) => nodes[k].alloc),
      inner,
    );
    ks.forEach((k, j) => {
      const rect = rects[j];
      if (rect.w < 1 || rect.h < 1) return;
      const open = nodes[k].isDir && kids[k].length > 0 && rect.w >= OPEN_W && rect.h >= OPEN_H;
      out.push({ ...rect, node: k, depth, head: open });
      if (open) fill(k, { x: rect.x + PAD, y: rect.y + HEAD, w: rect.w - 2 * PAD, h: rect.h - HEAD - PAD }, depth + 1);
    });
  };

  if (nodes.length) fill(0, r, 0);
  return out;
}

/** The deepest box under `(x, y)`: the last one that holds it, since children come after their parents. */
export function hitTest(boxes: Box[], x: number, y: number): Box | undefined {
  for (let i = boxes.length - 1; i >= 0; i--) {
    const b = boxes[i];
    if (x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h) return b;
  }
  return undefined;
}
