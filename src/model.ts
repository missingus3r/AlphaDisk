// TS mirror of `src-tauri/src/model.rs` (serde camelCase; enums as their serialized strings).
import { k } from "./i18n";

export type Mode = "mft" | "walk";
export type Phase = "loading" | "scanning" | "building" | "catchingUp" | "ready" | "error";
export type SortKey = "match" | "name" | "size" | "date" | "path";

/** The orders of Buscar, in the order they are offered (spec 5.4: match quality first). Labels go through `t()`. */
export const SEARCH_SORTS: { key: SortKey; label: string }[] = [
  { key: "match", label: k("coincidencia") },
  { key: "name", label: k("nombre") },
  { key: "size", label: k("tamaño") },
  { key: "date", label: k("fecha") },
  { key: "path", label: k("carpeta") },
];

export interface EntryRow {
  /** `(vol_idx << 32) | id` */
  key: number;
  id: number;
  name: string;
  dir: string;
  isDir: boolean;
  size: number;
  /** Folders: of the whole subtree. */
  alloc: number;
  /** Unix seconds. */
  mtime: number;
  /** Category id (folders: the dominant one). */
  cat: number;
  /** `"C:"` */
  volume: string;
  cloud: boolean;
  deleted: boolean;
}

export interface VolumeInfo {
  letter: string;
  label: string;
  fs: string;
  capacity: number;
  free: number;
  cloud: boolean;
  selected: boolean;
}

export interface VolumeStatus {
  letter: string;
  mode: Mode;
  phase: Phase;
  files: number;
  bytes: number;
  byCat: number[];
  capacity: number;
  free: number;
  upToDate: boolean;
  /** The index on screen can be behind the disk (a saved one, or one that lost live changes); never in a first pass. */
  stale: boolean;
  error: string | null;
}

export interface AppStatus {
  elevated: boolean;
  firstRun: boolean;
  volumes: VolumeStatus[];
}

export interface SearchPage {
  gen: number;
  total: number;
  rows: EntryRow[];
}

/** A heavy folder (dependencies or build output) of a project. */
export interface HeavyRow {
  row: EntryRow;
  kind: string;
  /** The command that regenerates it («npm install»). */
  hint: string;
}

/** Reply item of `projects`: the project's folder (its size is the subtree's), its markers and heavy folders (largest first). */
export interface ProjectRow {
  row: EntryRow;
  markers: string[];
  heavyAlloc: number;
  /** Unix seconds; 0 when unknown. */
  lastActivity: number;
  heavy: HeavyRow[];
}

/** A group of `cleanup`: what it holds (largest first). The Recycle Bin group has no items. */
export interface CleanupGroup {
  key: string;
  /** Spanish, shown through `t()`. */
  title: string;
  /** Spanish text for `t()`; when `noteArg` is set it is already filled in, so translate the template instead. */
  note: string | null;
  noteArg: string | null;
  alloc: number;
  action: "recycle" | "openRecycleBin";
  items: EntryRow[];
}

/** Reply of `large`: how many files match and the requested page. */
export interface LargePage {
  total: number;
  rows: EntryRow[];
}

export interface ExtTotal {
  /** Lowercase, no dot; or the labels `(sin extensión)` and `(otras)`. */
  ext: string;
  bytes: number;
  files: number;
}

export interface CatTotal {
  cat: number;
  bytes: number;
  files: number;
  exts: ExtTotal[];
}

/** Labels of `ExtTotal.ext` that are not extensions (same text as `tabs/types.rs`). */
export const NO_EXT = "(sin extensión)";
export const OTHER_EXTS = "(otras)";

/** Payload of `index-changed`. `reset`: the volume's whole index was replaced, old ids are gone. */
export interface IndexChanged {
  letter: string;
  reset?: boolean;
}

export type TabId = "search" | "large" | "folders" | "types" | "projects" | "cleanup" | "apps" | "map";

/** Tabs in title bar order (keys 1–8). `label` goes in the title bar, `title` in the header. */
export const TABS: { id: TabId; label: string; title: string }[] = [
  { id: "search", label: k("Buscar"), title: k("Buscar") },
  { id: "large", label: k("Grandes"), title: k("Archivos grandes") },
  { id: "folders", label: k("Carpetas"), title: k("Carpetas") },
  { id: "types", label: k("Tipos"), title: k("Tipos de archivo") },
  { id: "projects", label: k("Proyectos"), title: k("Proyectos") },
  { id: "cleanup", label: k("Limpieza"), title: k("Limpieza") },
  { id: "apps", label: k("Apps"), title: k("Apps") },
  { id: "map", label: k("Mapa"), title: k("Mapa") },
];

export const TAB_IDS: TabId[] = TABS.map((t) => t.id);

/** A step of the path above a folder (the first one is the volume). */
export interface Crumb {
  id: number;
  name: string;
}

/** Reply of `folder`: the folder shown, its path and totals, and its largest children (`total` counts all). */
export interface FolderPage {
  id: number;
  /** The epoch of the index `id` belongs to: send it back with `id`. */
  epoch: number;
  crumbs: Crumb[];
  totals: { alloc: number; size: number; files: number; byCat: number[] };
  total: number;
  rows: EntryRow[];
}

/** A block of the Mapa. Node 0 is the folder shown (`parent` -1); a parent always comes before its children. */
export interface MapNode {
  /** `null` for a «resto» block: what was too small to draw, together. */
  id: number | null;
  parent: number;
  name: string;
  /** Folders: the whole subtree. */
  alloc: number;
  /** Category id (folders: the dominant one). */
  cat: number;
  isDir: boolean;
  /** «Resto»: how many entries it stands for. */
  rest: number;
}

/** Reply of `treemap`: the folder shown (like `FolderPage`), its full path and its blocks. */
export interface MapPage {
  id: number;
  epoch: number;
  crumbs: Crumb[];
  totals: { alloc: number; size: number; files: number; byCat: number[] };
  path: string;
  nodes: MapNode[];
}

/** Reply of `recycle`: what happened to each path (as it was sent). `[path, reason]` pairs. */
export interface RecycleReport {
  /** In the Recycle Bin. */
  recycled: string[];
  /** Still where they were, with Windows' reason. */
  failed: [string, string][];
  /** Protected zones: never sent to Windows. */
  blocked: [string, string][];
  /** Gone for good: they did not fit in the Recycle Bin and the user said yes when Windows asked. */
  deleted: string[];
  /** Gone from their place, but Windows did not say where and the Recycle Bin does not have them. */
  unconfirmed: string[];
}

/** Reply item of `apps`: an installed program. `fromIndex` tells whether `bytes` is its folder's size or the installer's estimate. */
export interface AppRow {
  name: string;
  publisher: string | null;
  location: string | null;
  bytes: number;
  fromIndex: boolean;
  /** `YYYY-MM-DD`. */
  installDate: string | null;
}
