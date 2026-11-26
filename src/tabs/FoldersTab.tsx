import { createEffect, createSignal, on, onCleanup, Show } from "solid-js";
import { revealSelected } from "../actions";
import * as api from "../api";
import { formatCount } from "../format";
import { t } from "../i18n";
import { FileList, MarkSummary } from "../list/FileList";
import type { Crumb, EntryRow } from "../model";
import { activators, currentRow, filter, folderNav, folderPos, headerLetter, indexTick, lists, marks, resetsHeader, setFilter, setFolderInfo, setFolderPos, statuses, ui, volumeReset } from "../store";

/** Same pace as the other tabs: index changes refresh the list at most this often. */
const REFRESH_MS = 1500;
/** The window gets this many children at most (`tabs::FOLDER_ROWS`). */
const SENT = 5000;

/**
 * Carpetas: one folder at a time, its children from the largest to the smallest (a folder counts as
 * its whole subtree). Enter or a double click goes into a folder, Backspace or a breadcrumb goes up.
 * The grid, legend and big number in the header describe the folder shown.
 */
export function FoldersTab() {
  const list = lists.folders;
  const letter = () => headerLetter();

  const [rows, setRows] = createSignal<EntryRow[]>([]);
  const [total, setTotal] = createSignal(0);
  const [folderAlloc, setFolderAlloc] = createSignal(0);
  const [settled, setSettled] = createSignal(false);
  let seq = 0;
  let listEl: HTMLDivElement | undefined;
  /** Row to select once the next load arrives: the folder we just came out of. */
  let reselect: number | undefined;
  /** Path of the folder shown (the volume first), for `up` and for the breadcrumbs. */
  let lastCrumbs: Crumb[] = [];
  /** The epoch of the index the rows and crumbs on screen came from (their ids belong to it). */
  let shownEpoch = 0;

  /** The folder to show, when it is of the header volume (`undefined`: the root). */
  const pos = () => {
    const p = folderPos();
    return p && p.letter === letter() ? p : undefined;
  };
  const viewKey = () => `${letter()}|${pos()?.id ?? "root"}|${filter("folders").trim()}`;
  let key = "";

  /** Loads the current folder. `keep`: a refresh of the same view, so selection and scroll stay. */
  async function load(keep: boolean) {
    const my = ++seq;
    const l = letter();
    const k = viewKey();
    if (!keep) {
      key = k;
      setSettled(false);
    }
    if (!l) {
      setRows([]);
      setTotal(0);
      setFolderInfo(null);
      list.setCount(0);
      setSettled(true);
      return;
    }
    let res;
    try {
      res = await api.folder(l, pos()?.id, pos()?.epoch, filter("folders"));
    } catch {
      if (my === seq) setSettled(true);
      return;
    }
    if (my !== seq || k !== viewKey()) return;
    keep = keep && key === k;
    key = k;
    if (!res) {
      setRows([]);
      setTotal(0);
      setFolderInfo(null);
      list.setCount(0);
      setSettled(true);
      return;
    }
    // A folder that is gone (or an id of a replaced index) comes back as the root: follow it.
    const shown = res.crumbs.length > 1 ? res.id : undefined;
    if (shown !== pos()?.id || (shown !== undefined && res.epoch !== pos()?.epoch)) setFolderPos(shown === undefined ? undefined : { letter: l, epoch: res.epoch, id: shown });
    shownEpoch = res.epoch;
    lastCrumbs = res.crumbs;
    setRows(res.rows);
    setTotal(res.total);
    setFolderAlloc(res.totals.alloc);
    setFolderInfo({ crumbs: res.crumbs, alloc: res.totals.alloc, byCat: res.totals.byCat });
    list.setCount(res.rows.length);
    if (keep) list.setSelected(Math.min(list.selected(), Math.max(0, res.rows.length - 1)));
    else {
      const at = reselect === undefined ? -1 : res.rows.findIndex((r) => r.id === reselect);
      list.setSelected(Math.max(0, at));
      if (listEl) listEl.scrollTop = 0;
      // Bring the folder we came from into view (the list scrolls to the selection when it changes).
    }
    reselect = undefined;
    setSettled(true);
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

  /** Goes to folder `id` (`undefined`: the volume's root). The box's filter belonged to the folder left. */
  function go(id: number | undefined, from?: number) {
    reselect = from;
    if (filter("folders")) setFilter("folders", "");
    const l = letter();
    setFolderPos(id === undefined || !l ? undefined : { letter: l, epoch: shownEpoch, id });
  }
  /** Enter or a double click: a folder opens here, a file shows in Explorer. */
  const enter = (i: number) => {
    const r = rows()[i];
    if (!r) return;
    if (r.isDir && !r.deleted) go(r.id);
    else revealSelected("folders");
  };
  const up = () => {
    const path = lastCrumbs;
    if (path.length < 2) return;
    go(path.length > 2 ? path[path.length - 2].id : undefined, path[path.length - 1].id);
  };
  folderNav.up = up;
  folderNav.go = (id) => {
    const i = lastCrumbs.findIndex((c) => c.id === id);
    if (i < 0 || i === lastCrumbs.length - 1) return;
    go(i === 0 ? undefined : id, lastCrumbs[i + 1]?.id);
  };
  activators.folders = () => enter(list.selected());
  currentRow.folders = () => rows()[list.selected()];
  onCleanup(() => {
    delete folderNav.up;
    delete folderNav.go;
    delete activators.folders;
    delete currentRow.folders;
  });
  // A new view (volume, folder or filter) starts from the top; live changes refresh it in place.
  createEffect(on(viewKey, () => void load(false)));
  createEffect(on(indexTick, () => void refresh(), { defer: true }));
  createEffect(
    on(
      volumeReset,
      (r) => {
        // The volume's index was replaced: the ids are gone, so back to the root (`handleReset` dropped the position).
        if (!resetsHeader(r)) return;
        reselect = undefined;
        void load(false);
      },
      { defer: true },
    ),
  );

  const indexing = () => Object.values(statuses()).some((s) => s.phase !== "ready" && s.phase !== "error");
  const q = () => filter("folders").trim();
  const share = (r: EntryRow) => {
    const all = folderAlloc();
    if (all <= 0) return "";
    const p = (r.alloc / all) * 100;
    return t("{p} % de la carpeta", { p: p >= 1 ? String(Math.round(p)) : p >= 0.1 ? p.toFixed(1).replace(".", ",") : "< 0,1" });
  };
  const caption = () => {
    const n = total() === 1 ? t("1 elemento") : t("{n} elementos", { n: formatCount(total()) });
    return total() > SENT ? t("Los {n} más grandes de {all} elementos", { n: formatCount(SENT), all: formatCount(total()) }) : n;
  };
  const maxAlloc = () => rows().reduce((m, r) => Math.max(m, r.alloc), 0);

  return (
    <div class="tab-body folders-tab">
      <Show
        when={rows().length > 0}
        fallback={
          <div class="empty">
            <Show when={settled()}>
              <p class="empty-title">{q() ? t("Nada coincide con «{q}»", { q: q() }) : t("Esta carpeta está vacía")}</p>
              <p class="empty-note">{indexing() ? t("Todavía se está analizando el disco: lo que encuentre aparece cuando termine.") : q() ? t("Probá con menos palabras o sin filtros.") : t("Retroceso vuelve a la carpeta de arriba.")}</p>
            </Show>
          </div>
        }
      >
        <div class="list-head">
          <span>{caption()}</span>
          <MarkSummary tab="folders" />
        </div>
        <FileList
          ref={(e) => {
            listEl = e;
            ui.list = e;
          }}
          total={rows().length}
          row={(i) => rows()[i]}
          need={() => {}}
          maxAlloc={maxAlloc()}
          selected={list.selected()}
          subtitle={share}
          isMarked={(r) => marks("folders").has(r.key)}
          onSelect={(i) => list.setSelected(i)}
          onActivate={enter}
        />
      </Show>
    </div>
  );
}
