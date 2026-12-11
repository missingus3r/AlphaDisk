import { createMemo, createSignal, onCleanup, onSettled, Show } from "solid-js";
import { onChange } from "../reactive";
import * as api from "../api";
import { category, hasTipo } from "../categories";
import { formatCount, formatSize } from "../format";
import { lang, t } from "../i18n";
import { HEAD, hitTest, layoutMap, type Box } from "../map/layout";
import type { EntryRow, MapPage } from "../model";
import { joinPath } from "../platform";
import { currentRow, filter, headerLetter, indexTick, mapNav, mapPos, markers, resetsHeader, setMapInfo, setMapPos, statuses, ui, volumeReset } from "../store";

/** Blocks asked for (`tabs::MAX_MAP_NODES` caps it at 20.000). */
const MAP_NODES = 4000;
/** A map moves under the mouse when it is redrawn: index changes refresh it at most this often. */
const REFRESH_MS = 5000;
/** One pixel of the dark background between blocks. */
const GAP = 1;

const FONT = '"Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
const BG = "#0e0e10";
/** An open folder: its body (seen between its children) and its title strip. */
const FOLDER_BODY = "#141417";
const FOLDER_HEAD = "#1f1f24";
/** What was too small to draw, together. */
const REST = "#2a2a30";

/** `hex` mixed with the background: `t` 0 is the color, 1 the background. */
function mix(hex: string, t: number): string {
  const c = (i: number) => parseInt(hex.slice(i, i + 2), 16);
  const b = (i: number) => parseInt(BG.slice(i, i + 2), 16);
  const m = (i: number) => Math.round(c(i) * (1 - t) + b(i) * t);
  return `rgb(${m(1)}, ${m(3)}, ${m(5)})`;
}

/** Dark text on light colors (yellow, sky blue), light text on the rest. */
function textOn(hex: string): string {
  const v = (i: number) => {
    const x = parseInt(hex.slice(i, i + 2), 16) / 255;
    return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
  };
  const lum = 0.2126 * v(1) + 0.7152 * v(3) + 0.0722 * v(5);
  return lum > 0.4 ? "rgba(14, 14, 16, 0.86)" : "rgba(255, 255, 255, 0.92)";
}

/** `text` cut with «…» to fit `max` pixels; empty when not even a few letters fit. */
function fit(ctx: CanvasRenderingContext2D, text: string, max: number): string {
  if (ctx.measureText(text).width <= max) return text;
  let lo = 0;
  let hi = text.length;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (ctx.measureText(text.slice(0, mid) + "…").width <= max) lo = mid;
    else hi = mid - 1;
  }
  return lo >= 3 ? text.slice(0, lo) + "…" : "";
}

/**
 * Mapa: the folder shown (the header volume's root at first) as nested blocks, each as big as what it takes, in
 * the colors of the grid. A click on a folder goes into it, a click on a file picks it (↵ shows it, Supr sends it to
 * the Recycle Bin); Backspace, Esc or a breadcrumb go up. The legend (the `tipo:` words of the tab's text) dims the
 * other categories.
 */
export function MapTab() {
  const letter = () => headerLetter();
  const [page, setPage] = createSignal<MapPage | null>(null);
  const [settled, setSettled] = createSignal(false);
  const [size, setSize] = createSignal({ w: 0, h: 0 });
  /** Where the mouse is on the canvas: the block under it comes from the layout on screen now (`hover`), so a
   * refresh that moves the blocks never leaves the outline or the line below on another block. */
  const [mouse, setMouse] = createSignal<{ x: number; y: number } | null>(null);
  /** The file picked, by entry id (positions change with every refresh). */
  const [picked, setPicked] = createSignal<number | null>(null);
  let wrap!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;
  let seq = 0;

  /** The folder to show, when it is of the header volume (`undefined`: the root). */
  const pos = () => {
    const p = mapPos();
    return p && p.letter === letter() ? p : undefined;
  };
  const viewKey = () => `${letter()}|${pos()?.id ?? "root"}`;
  let key = "";

  async function load(keep: boolean) {
    const my = ++seq;
    const l = letter();
    const k = viewKey();
    if (!keep) {
      key = k;
      setSettled(false);
      setPicked(null);
    }
    if (!l) {
      setPage(null);
      setMapInfo(null);
      setSettled(true);
      return;
    }
    let res: MapPage | null;
    try {
      res = await api.treemap(l, pos()?.id, pos()?.epoch, MAP_NODES);
    } catch {
      if (my === seq) setSettled(true);
      return;
    }
    if (my !== seq || k !== viewKey()) return;
    key = k;
    setPage(res);
    setSettled(true);
    if (!res) {
      setMapInfo(null);
      return;
    }
    // A folder that is gone (or an id of a replaced index) comes back as the root: follow it.
    const shown = res.crumbs.length > 1 ? res.id : undefined;
    if (shown !== pos()?.id || (shown !== undefined && res.epoch !== pos()?.epoch)) setMapPos(shown === undefined ? undefined : { letter: l, epoch: res.epoch, id: shown });
    setMapInfo({ crumbs: res.crumbs, alloc: res.totals.alloc, byCat: res.totals.byCat });
    // The file picked stays picked while it is still on the map.
    const p = picked();
    if (p !== null && !res.nodes.some((n) => n.id === p && !n.isDir)) setPicked(null);
  }

  // One refresh at a time and at most every REFRESH_MS.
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
      await load(true);
    } finally {
      refreshing = false;
    }
    if (dirty) refresh();
  }
  onCleanup(() => clearTimeout(timer));

  /** Goes to folder `id` (`undefined`: the volume's root). */
  function go(id: number | undefined) {
    const l = letter();
    const p = page();
    setMapPos(id === undefined || !l || !p ? undefined : { letter: l, epoch: p.epoch, id });
  }
  mapNav.up = () => {
    const c = page()?.crumbs ?? [];
    if (c.length < 2) return;
    go(c.length > 2 ? c[c.length - 2].id : undefined);
  };
  mapNav.go = (id) => {
    const c = page()?.crumbs ?? [];
    const i = c.findIndex((x) => x.id === id);
    if (i < 0 || i === c.length - 1) return;
    go(i === 0 ? undefined : id);
  };

  /** Full path of node `i`: the folder shown's path and the names down to it. */
  const pathOf = (i: number): string => {
    const p = page()!;
    const names: string[] = [];
    for (let at = i; at > 0; at = p.nodes[at].parent) names.unshift(p.nodes[at].name);
    return names.reduce((dir, name) => joinPath(dir, name), p.path);
  };

  /** The file picked as a row, for ↵ and Supr (`actions.ts`). */
  const pickedRow = (): EntryRow | undefined => {
    const p = page();
    const id = picked();
    const l = letter();
    if (!p || id === null || !l) return undefined;
    const i = p.nodes.findIndex((n) => n.id === id && !n.isDir);
    if (i < 0) return undefined;
    const n = p.nodes[i];
    return { key: id, id, name: n.name, dir: pathOf(n.parent), isDir: false, size: n.alloc, alloc: n.alloc, mtime: 0, cat: n.cat, volume: l, cloud: false, deleted: false };
  };
  currentRow.map = pickedRow;
  // Nothing is marked on the map: space does nothing here.
  markers.map = () => {};
  onCleanup(() => {
    delete mapNav.up;
    delete mapNav.go;
    delete currentRow.map;
    delete markers.map;
  });

  const boxes = createMemo<Box[]>(() => {
    const p = page();
    const s = size();
    return p && s.w > 0 && s.h > 0 ? layoutMap(p.nodes, { x: 0, y: 0, w: s.w, h: s.h }) : [];
  });
  /** The node under the mouse in the layout on screen. */
  const hover = createMemo<number | null>(() => {
    const m = mouse();
    return m ? (hitTest(boxes(), m.x, m.y)?.node ?? null) : null;
  });

  /** Categories the legend picked (`tipo:` in the tab's text); empty: all of them. */
  const activeCats = () => {
    const text = filter("map");
    const out = new Set<number>();
    for (let c = 0; c < 10; c++) if (hasTipo(text, c)) out.add(c);
    return out;
  };

  /** Everything a frame depends on (read in the effect's tracking half; the labels also follow the language). */
  const frame = () => ({ size: size(), p: page(), bs: boxes(), active: activeCats(), hov: hover(), pick: picked(), lang: lang() });
  type Frame = ReturnType<typeof frame>;

  function draw({ size: { w, h }, p, bs, active, hov, pick }: Frame) {
    const dpr = window.devicePixelRatio || 1;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    if (!p) return;
    ctx.textBaseline = "alphabetic";
    let hoverBox: Box | undefined;
    let pickBox: Box | undefined;
    for (const b of bs) {
      const n = p.nodes[b.node];
      const bw = b.w - GAP;
      const bh = b.h - GAP;
      if (bw <= 0 || bh <= 0) continue;
      if (b.node === hov) hoverBox = b;
      if (pick !== null && n.id === pick && !n.isDir) pickBox = b;
      if (b.head) {
        // An open folder: a quiet body (seen between its children) and its name and size on the strip.
        ctx.fillStyle = FOLDER_BODY;
        ctx.fillRect(b.x, b.y, bw, bh);
        ctx.fillStyle = FOLDER_HEAD;
        ctx.fillRect(b.x, b.y, bw, HEAD - GAP);
        ctx.font = `600 11px ${FONT}`;
        const name = fit(ctx, n.name, bw - 12);
        if (name) {
          ctx.fillStyle = "#b6b6be";
          ctx.fillText(name, b.x + 6, b.y + 12);
          const nameW = ctx.measureText(name).width;
          ctx.font = `400 11px ${FONT}`;
          const sz = formatSize(n.alloc);
          if (nameW + ctx.measureText(sz).width + 22 <= bw) {
            ctx.fillStyle = "#86868f";
            ctx.fillText(sz, b.x + 6 + nameW + 8, b.y + 12);
          }
        }
        continue;
      }
      const rest = n.id === null;
      const color = rest ? REST : category(n.cat).color;
      const dim = active.size > 0 && (rest || !active.has(n.cat));
      ctx.fillStyle = rest ? REST : mix(color, dim ? 0.82 : 0.1);
      ctx.fillRect(b.x, b.y, bw, bh);
      // A closed folder: a darker line on top tells it apart from a file.
      if (n.isDir && bh > 8) {
        ctx.fillStyle = "rgba(14, 14, 16, 0.35)";
        ctx.fillRect(b.x, b.y, bw, Math.min(4, bh / 4));
      }
      if (dim || bw < 40 || bh < 18) continue;
      ctx.fillStyle = rest ? "#86868f" : textOn(color);
      ctx.font = `600 11px ${FONT}`;
      const label = rest ? (n.rest === 1 ? t("1 elemento más") : t("{n} elementos más", { n: formatCount(n.rest) })) : n.name;
      const name = fit(ctx, label, bw - 12);
      if (!name) continue;
      ctx.fillText(name, b.x + 6, b.y + 15);
      if (bh >= 34) {
        ctx.font = `400 11px ${FONT}`;
        const sz = fit(ctx, formatSize(n.alloc), bw - 12);
        if (sz) ctx.fillText(sz, b.x + 6, b.y + 29);
      }
    }
    // The block under the mouse and the file picked: a thin light outline, the picked one brighter.
    const outline = (b: Box, color: string, width: number) => {
      ctx.strokeStyle = color;
      ctx.lineWidth = width;
      ctx.strokeRect(b.x + width / 2, b.y + width / 2, b.w - GAP - width, b.h - GAP - width);
    };
    if (hoverBox && hoverBox !== pickBox) outline(hoverBox, "rgba(236, 236, 239, 0.55)", 1);
    if (pickBox) outline(pickBox, "#ececef", 2);
  }

  onChange(frame, draw);

  onSettled(() => {
    const measure = () => setSize({ w: wrap.clientWidth, h: wrap.clientHeight });
    const ro = new ResizeObserver(measure);
    ro.observe(wrap);
    measure();
    // Redraw sharp when the window moves to a screen with another scale.
    const onDpr = () => draw(frame());
    window.addEventListener("resize", onDpr);
    ui.list = wrap;
    wrap.focus();
    return () => {
      ro.disconnect();
      window.removeEventListener("resize", onDpr);
    };
  });

  const at = (e: MouseEvent) => {
    const r = canvas.getBoundingClientRect();
    return hitTest(boxes(), e.clientX - r.left, e.clientY - r.top);
  };
  const onMove = (e: MouseEvent) => {
    const r = canvas.getBoundingClientRect();
    const m = { x: e.clientX - r.left, y: e.clientY - r.top };
    setMouse(m);
    // The block under the mouse now: `hover()` still has the last position until the update is flushed.
    const i = hitTest(boxes(), m.x, m.y)?.node;
    const n = i !== undefined ? page()?.nodes[i] : undefined;
    wrap.style.cursor = n && (n.isDir || n.id !== null) ? "pointer" : "default";
  };
  const onClick = (e: MouseEvent) => {
    const p = page();
    const b = at(e);
    if (!p || !b) return;
    const n = p.nodes[b.node];
    if (n.id === null) {
      // «Resto»: into the folder it belongs to (when that is not the one shown).
      const parent = p.nodes[n.parent];
      if (n.parent > 0 && parent.id !== null) go(parent.id);
      return;
    }
    if (n.isDir) go(n.id);
    else setPicked(n.id);
  };

  /** The line under the map: what the mouse is on, else the file picked, else how to move around. */
  const info = () => {
    const p = page();
    const i = hover() ?? (picked() !== null ? (p?.nodes.findIndex((n) => n.id === picked() && !n.isDir) ?? -1) : -1);
    if (!p || i === null || i < 0) return null;
    const n = p.nodes[i];
    if (!n) return null;
    if (n.id === null) {
      return { path: pathOf(n.parent), size: formatSize(n.alloc), kind: n.rest === 1 ? t("1 elemento más chico") : t("{n} elementos más chicos", { n: formatCount(n.rest) }) };
    }
    return { path: pathOf(i), size: formatSize(n.alloc), kind: n.isDir ? t("Carpeta") : t(category(n.cat).tag) };
  };

  // A new view (volume or folder) starts fresh; live changes refresh it in place.
  onChange(viewKey, () => void load(false));
  onChange(indexTick, () => void refresh(), { defer: true });
  onChange(
    volumeReset,
    (r) => {
      // The volume's index was replaced: the ids are gone, so back to the root (`handleReset` dropped the position).
      if (resetsHeader(r)) void load(false);
    },
    { defer: true },
  );

  const indexing = () => Object.values(statuses()).some((s) => s.phase !== "ready" && s.phase !== "error");
  const empty = () => settled() && (!page() || (page()?.nodes.length ?? 0) < 2);

  return (
    <div class="tab-body map-tab">
      <div class="map-wrap" ref={wrap} tabindex={0} onMouseMove={onMove} onMouseLeave={() => setMouse(null)} onClick={onClick}>
        <canvas class="map-canvas" ref={canvas} style={{ width: `${size().w}px`, height: `${size().h}px` }} />
        <Show when={empty()}>
          <div class="empty map-empty">
            <p class="empty-title">{page() ? t("Esta carpeta está vacía") : t("Este disco todavía no está indexado")}</p>
            <p class="empty-note">{indexing() ? t("Todavía se está analizando el disco: lo que encuentre aparece cuando termine.") : t("Retroceso vuelve a la carpeta de arriba.")}</p>
          </div>
        </Show>
      </div>
      <div class="map-info">
        <Show when={info()} fallback={<span class="map-hint">{t("Clic en una carpeta para entrar; retroceso o Esc para subir.")}</span>}>
          {(x) => (
            <>
              <span class="map-path">{x().path}</span>
              <span class="map-size">{x().size}</span>
              <span class="map-kind">{x().kind}</span>
            </>
          )}
        </Show>
      </div>
    </div>
  );
}
