// Typed wrappers over the Tauri commands and events of `src-tauri/src/commands.rs`.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AppRow, AppStatus, CatTotal, CleanupGroup, EntryRow, FolderPage, IndexChanged, LargePage, MapPage, ProjectRow, RecycleReport, SearchPage, SortKey, VolumeInfo, VolumeStatus } from "./model";

export const volumes = () => invoke<VolumeInfo[]>("volumes");
export const setVolumes = (letters: string[]) => invoke<void>("set_volumes", { letters });
export const status = () => invoke<AppStatus>("status");
/** Tells the engine whether anything is marked: it never compacts an index while something is. */
export const setMarked = (any: boolean) => invoke<void>("set_marked", { any });
/** `--measure-queries` (measurement only): null without it, [] until its file exists. */
export const measureQueries = () => invoke<string[] | null>("measure_queries");
/** Measurement only: `q` was typed into the box (the script counts them). */
export const measureTyped = (q: string) => invoke<void>("measure_typed", { q });
/** Relaunches as admin (Windows asks first); this window closes if accepted. `false`: the user said no. */
export const elevate = () => invoke<boolean>("elevate");
/** First page (200 rows) of a new search; every call bumps `gen` and cancels the previous one. */
export const search = (q: string, sort: SortKey) => invoke<SearchPage>("search", { q, sort });
/** Rows of the search `gen`; empty when a newer search exists. */
export const page = (gen: number, offset: number, limit: number) => invoke<EntryRow[]>("page", { gen, offset, limit });
/** «Grandes»: the files of a volume that match `filter` (the tab's box), largest first. */
export const large = (letter: string, filter: string, offset: number, limit: number) => invoke<LargePage>("large", { letter, filter, offset, limit });
/** Buscar with the box empty: the `limit` largest files of a volume (no full sort, cheap to ask again). */
export const topFiles = (letter: string, limit: number) => invoke<EntryRow[]>("top_files", { letter, limit });
/** «Tipos»: bytes and files per category and extension of a volume. */
export const types = (letter: string) => invoke<CatTotal[]>("types", { letter });
/**
 * «Carpetas»: a folder of a volume with its children that match `filter`, largest first. `id` counts only with
 * the `epoch` it came with (`FolderPage.epoch`); without it, or when it is gone, the root comes back. `null`: the volume is not indexed.
 */
export const folder = (letter: string, id: number | undefined, epoch: number | undefined, filter: string) =>
  invoke<FolderPage | null>("folder", { letter, id: id ?? null, epoch: epoch ?? null, filter });

/** «Mapa»: the blocks under a folder of a volume (at most `maxNodes`); `id` and `epoch` as in `folder`. `null`: not indexed. */
export const treemap = (letter: string, id: number | undefined, epoch: number | undefined, maxNodes: number) =>
  invoke<MapPage | null>("treemap", { letter, id: id ?? null, epoch: epoch ?? null, maxNodes });

/** «Proyectos»: the code projects of a volume whose folder matches `filter`, the largest first. */
export const projects = (letter: string, filter: string) => invoke<ProjectRow[]>("projects", { letter, filter });

/** «Limpieza»: groups of things that can go to the Recycle Bin, from the index of a volume, narrowed by `filter` (the tab's box). Nothing comes chosen. */
export const cleanup = (letter: string, filter: string) => invoke<CleanupGroup[]>("cleanup", { letter, filter });
export const apps = () => invoke<AppRow[]>("apps");

/** Opens a file with its program (a folder in Explorer), never as admin. Rejects with the reason. */
export const openPath = (path: string) => invoke<void>("open_path", { path });
/** Shows a file selected in Explorer, never as admin. Rejects with the reason. */
export const revealPath = (path: string) => invoke<void>("reveal_path", { path });
/** The paths that can never go to the Recycle Bin, each with why (Spanish, shown through `t()`). */
export const checkProtected = (paths: string[]) => invoke<[string, string][]>("check_protected", { paths });
/** Sends paths to the Recycle Bin (protected ones are left out again by the backend). */
export const recycle = (paths: string[]) => invoke<RecycleReport>("recycle", { paths });
/** Windows' Recycle Bin folder (it is emptied from Windows, never from the app). */
export const openRecycleBin = () => invoke<void>("open_recycle_bin");
/** Settings › Apps (where programs are uninstalled). */
export const openAppsSettings = () => invoke<void>("open_apps_settings");

export const onIndexProgress = (f: (s: VolumeStatus) => void): Promise<UnlistenFn> => listen<VolumeStatus>("index-progress", (e) => f(e.payload));
export const onIndexChanged = (f: (c: IndexChanged) => void): Promise<UnlistenFn> => listen<IndexChanged>("index-changed", (e) => f(e.payload));
