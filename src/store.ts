// App-wide state: active tab, the text of the top box per tab, volumes and their progress.
import { createSignal, type Accessor, type Signal } from "solid-js";
import type { GroupMode } from "./list/group";
import { TAB_IDS, type Crumb, type EntryRow, type SortKey, type TabId, type VolumeInfo, type VolumeStatus } from "./model";

export const [tab, setTab] = createSignal<TabId>("search");

/**
 * The top box keeps one text per tab: in Buscar it is the search, in the other tabs the filter of that
 * tab's list (Tasks 12–17 pass it to their commands).
 */
const filters = Object.fromEntries(TAB_IDS.map((id) => [id, createSignal("")])) as Record<TabId, Signal<string>>;
export const filter = (id: TabId): string => filters[id][0]();
export const setFilter = (id: TabId, text: string): void => void filters[id][1](text);

/** Selection and row count of each tab's list (the keyboard moves the active one). */
export interface ListState {
  selected: Accessor<number>;
  setSelected: (i: number) => void;
  count: () => number;
  setCount: (n: number) => void;
  /** Rows the selection steps over (group headers). */
  skip?: (i: number) => boolean;
}

function listState(): ListState {
  const [selected, setSelected] = createSignal(0);
  // Only the keyboard reads the count, when a key comes: a plain number is always current (a signal would keep
  // the old count until the next flush, and nothing on screen follows it).
  let count = 0;
  return { selected, setSelected: (i) => setSelected(i), count: () => count, setCount: (n) => void (count = n) };
}

export const lists = Object.fromEntries(TAB_IDS.map((id) => [id, listState()])) as Record<TabId, ListState>;

export function moveSelection(id: TabId, by: number): void {
  const l = lists[id];
  const n = l.count();
  if (n === 0) return;
  const dir = by < 0 ? -1 : 1;
  let i = Math.min(n - 1, Math.max(0, l.selected() + by));
  while (l.skip?.(i) && i + dir >= 0 && i + dir < n) i += dir;
  // Nothing to step onto in that direction (the first rows are headers): stay.
  if (!l.skip?.(i)) l.setSelected(i);
}

/** Order of Buscar's results (the choice above its list). */
export const [searchSort, setSearchSort] = createSignal<SortKey>("match");

/** Grouping of the Grandes list (`c` cycles it). */
export const [groupMode, setGroupMode] = createSignal<GroupMode>("none");

/** What Enter does in a tab whose rows are not only files to show (Tipos; Carpetas goes into folders). */
export const activators: Partial<Record<TabId, () => void>> = {};

/** What Supr does in a tab that asks its own question (Proyectos sends a project's heavy folders). */
export const recyclers: Partial<Record<TabId, () => void>> = {};

/** What space does in a tab whose lines are not plain rows (Limpieza marks a whole group from its heading). */
export const markers: Partial<Record<TabId, () => void>> = {};

/** The row under the selection of each file list (Buscar, Grandes, Carpetas): what Enter, Ctrl+Enter, space and Supr act on. */
export const currentRow: Partial<Record<TabId, () => EntryRow | undefined>> = {};

/**
 * A file or folder to act on: its full path, and its name and size to tell the user. `key`, `volume` (`"C:"`)
 * and `cloud` (a cloud drive, which has no Recycle Bin) are its row's.
 */
export interface Item {
  key?: number;
  path: string;
  name: string;
  alloc: number;
  volume?: string;
  cloud?: boolean;
}

const sameVolume = (a: string, b: string) => a.toUpperCase() === b.toUpperCase();
/** The volume of an item: its row's, or the drive its path starts with. */
const volumeOf = (it: Item) => it.volume ?? it.path.slice(0, 2);

/** The marks left when the index of `letter` is replaced: its row keys are other files now, the other volumes' stay. */
export function marksAfterReset(marks: ReadonlyMap<number, Item>, letter: string): ReadonlyMap<number, Item> {
  const kept = [...marks].filter(([, it]) => !sameVolume(volumeOf(it), letter));
  return kept.length === marks.size ? marks : new Map(kept);
}

/**
 * Marked rows of each tab (space), by row key. They keep their path and size, so Supr acts on them even
 * when they are no longer on screen. A volume whose index is replaced clears them (its keys are other files).
 */
const markSignals = Object.fromEntries(TAB_IDS.map((id) => [id, createSignal<ReadonlyMap<number, Item>>(new Map())])) as Record<
  TabId,
  Signal<ReadonlyMap<number, Item>>
>;
export const marks = (id: TabId): ReadonlyMap<number, Item> => markSignals[id][0]();
/**
 * Changes the marks of `id` from their latest value: a read right after a write still gives the last flushed
 * value, so two changes in one tick must build on the pending one. Returning `prev` changes nothing.
 */
const updateMarks = (id: TabId, fn: (prev: ReadonlyMap<number, Item>) => ReadonlyMap<number, Item>): void => void markSignals[id][1](fn);
export function toggleMark(id: TabId, item: Item): void {
  const key = item.key;
  if (key === undefined) return;
  updateMarks(id, (prev) => {
    const next = new Map(prev);
    if (next.has(key)) next.delete(key);
    else next.set(key, item);
    return next;
  });
}
/** Marks every one of `items` (the ones already marked stay). */
export function markAll(id: TabId, items: Item[]): void {
  updateMarks(id, (prev) => {
    const next = new Map(prev);
    for (const it of items) if (it.key !== undefined) next.set(it.key, it);
    return next;
  });
}
export function unmark(id: TabId, keys: Iterable<number>): void {
  updateMarks(id, (prev) => {
    const next = new Map(prev);
    for (const k of keys) next.delete(k);
    return next.size !== prev.size ? next : prev;
  });
}
/** Clears the marks of one tab, or of all of them. */
export function clearMarks(id?: TabId): void {
  for (const t of id ? [id] : TAB_IDS) updateMarks(t, (prev) => (prev.size ? new Map() : prev));
}
/** Whether any tab has something marked (the engine never compacts an index while one does). */
export const anyMarked = (): boolean => TAB_IDS.some((t) => marks(t).size > 0);
/** Drops, in every tab, the marks of the volume whose index was replaced. */
function dropMarksOf(letter: string): void {
  for (const t of TAB_IDS) updateMarks(t, (prev) => marksAfterReset(prev, letter));
}

export const [firstRun, setFirstRun] = createSignal(false);
export const [elevated, setElevated] = createSignal(false);
/** `volumes()`: letter, label, capacity and whether it is cloud or selected. */
export const [volumeInfos, setVolumeInfos] = createSignal<VolumeInfo[]>([]);
/** Latest `VolumeStatus` of each indexed volume, by letter. */
export const [statuses, setStatuses] = createSignal<Record<string, VolumeStatus>>({});
/** The user folder, for `~` in paths. */
export const [home, setHome] = createSignal("");

const [headerChoice, setHeaderChoice] = createSignal<string | null>(null);
export { setHeaderChoice };

const isCloud = (letter: string) => volumeInfos().some((v) => v.cloud && v.letter.toUpperCase() === letter.toUpperCase());

/** Indexed volumes that are not cloud drives: the ones the header, grid and legend can show. */
export const localLetters = (): string[] =>
  Object.keys(statuses())
    .filter((l) => !isCloud(l))
    .sort();

/** The volume of the header: the user's choice while it is indexed, else the first local one. */
export function headerLetter(): string | undefined {
  const locals = localLetters();
  const c = headerChoice();
  return c && locals.includes(c) ? c : locals[0];
}

export const headerStatus = (): VolumeStatus | undefined => {
  const l = headerLetter();
  return l ? statuses()[l] : undefined;
};

/** Bumped when the indexed data changed (live changes, or a volume finished indexing): views refresh. */
export const [indexTick, setIndexTick] = createSignal(0);
/**
 * The last volume whose whole index was replaced (`index-changed` with `reset`), `n` counting resets. The tabs
 * of one volume start over only when it is theirs; Buscar refreshes in place.
 */
export const [volumeReset, setVolumeReset] = createSignal<{ letter: string; n: number } | null>(null);
/** Whether `r` is a reset of the header volume (the tabs of one volume start over then). */
export const resetsHeader = (r: { letter: string } | null): boolean => !!r && sameVolume(r.letter, headerLetter() ?? "");

export const [helpOpen, setHelpOpen] = createSignal(false);
/** «Novedades» (the changelog) from the bottom bar; while open the shortcuts are off and Esc closes it. */
export const [changelogOpen, setChangelogOpen] = createSignal(false);
/** The drive picker outside the first run (from the volume menu). */
export const [pickerOpen, setPickerOpen] = createSignal(false);

/** Elements the keyboard handler moves the focus to. */
export const ui: { searchInput?: HTMLInputElement; list?: HTMLElement } = {};

/** The folder Carpetas shows: its path and totals (they feed the header, grid and legend), and the moves the keyboard and breadcrumbs ask for. */
export interface FolderInfo {
  crumbs: Crumb[];
  alloc: number;
  byCat: number[];
}
export const [folderInfo, setFolderInfo] = createSignal<FolderInfo | null>(null);
export const folderNav: { up?: () => void; go?: (id: number) => void } = {};
/**
 * The folder Carpetas shows (`undefined`: the root): its volume, the epoch of the index its id belongs to (an id
 * of another epoch is another entry, so the backend shows the root instead) and its id. Kept while Carpetas is
 * not on screen.
 */
export interface FolderPos {
  letter: string;
  epoch: number;
  id: number;
}
export const [folderPos, setFolderPos] = createSignal<FolderPos | undefined>(undefined);

/** The folder the Mapa shows, like Carpetas: path and totals for the header, grid and legend, and its moves. */
export const [mapInfo, setMapInfo] = createSignal<FolderInfo | null>(null);
export const mapNav: { up?: () => void; go?: (id: number) => void } = {};
/** The folder the Mapa shows (`undefined`: the root), kept while the Mapa is not on screen (see `FolderPos`). */
export const [mapPos, setMapPos] = createSignal<FolderPos | undefined>(undefined);

/**
 * The index of `letter` was replaced: its marks go (in every tab), Carpetas and the Mapa go back to the root if
 * they were in that volume, and the views hear about it (`volumeReset`).
 */
export function handleReset(letter: string): void {
  dropMarksOf(letter);
  setFolderPos((pos) => (pos && sameVolume(pos.letter, letter) ? undefined : pos));
  setMapPos((mp) => (mp && sameVolume(mp.letter, letter) ? undefined : mp));
  setVolumeReset((r) => ({ letter, n: (r?.n ?? 0) + 1 }));
}
