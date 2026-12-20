import { homeDir } from "@tauri-apps/api/path";
import { createEffect, createMemo, createSignal, Match, onSettled, Show, Switch } from "solid-js";
import { anyMarked } from "./store";
import { markSelected, openSelected, recycleFrom, revealSelected } from "./actions";
import * as api from "./api";
import { hasTipo, toggleTipo } from "./categories";
import { DiskCards } from "./DiskCards";
import { DrivePicker } from "./DrivePicker";
import { Grid, type GridData } from "./grid/Grid";
import { Header } from "./Header";
import { HelpOverlay } from "./HelpOverlay";
import { t } from "./i18n";
import { resolveKey, type Action } from "./keys";
import { Legend } from "./Legend";
import { nextGroupMode } from "./list/group";
import type { VolumeStatus } from "./model";
import { ShortcutBar } from "./ShortcutBar";
import { version as appVersion } from "../package.json";
import {
  activators,
  changelogOpen,
  clearMarks,
  filter,
  folderInfo,
  folderNav,
  groupMode,
  firstRun,
  headerStatus,
  handleReset,
  helpOpen,
  mapInfo,
  mapNav,
  markers,
  marks,
  moveSelection,
  pickerOpen,
  recyclers,
  setChangelogOpen,
  setElevated,
  setFilter,
  setGroupMode,
  setFirstRun,
  setHelpOpen,
  setHome,
  setIndexTick,
  setPickerOpen,
  setStatuses,
  setTab,
  setVolumeInfos,
  tab,
  ui,
  volumeInfos,
} from "./store";
import { FoldersTab } from "./tabs/FoldersTab";
import { MapTab } from "./tabs/MapTab";
import { LargeTab } from "./tabs/LargeTab";
import { AppsTab } from "./tabs/AppsTab";
import { CleanupTab } from "./tabs/CleanupTab";
import { ProjectsTab } from "./tabs/ProjectsTab";
import { SearchTab } from "./tabs/SearchTab";
import { TypesTab } from "./tabs/TypesTab";
import { TitleBar } from "./TitleBar";
import { ChangelogModal } from "./widgets/ChangelogModal";
import { ConfirmModal } from "./widgets/ConfirmModal";
import { pendingConfirm } from "./widgets/confirm";
import { ToastHost } from "./widgets/ToastHost";

const byLetter = (list: VolumeStatus[]) => Object.fromEntries(list.map((v) => [v.letter, v]));

/** Status and volume list from the backend (after start and after the selection changes). */
async function refreshVolumes() {
  const [st, vols] = await Promise.all([api.status(), api.volumes()]);
  setElevated(st.elevated);
  setFirstRun(st.firstRun);
  setVolumeInfos(vols);
  setStatuses(byLetter(st.volumes));
}

/** Puts the focus (and the caret at the end) in the top box. */
function focusBox(selectAll: boolean) {
  const input = ui.searchInput;
  if (!input) return;
  input.focus();
  if (selectAll) input.select();
  else input.setSelectionRange(input.value.length, input.value.length);
}

function act(a: Action) {
  switch (a.type) {
    case "typeToSearch":
      // From the list any character starts (or, in Buscar, continues) the search.
      if (tab() === "search") setFilter("search", filter("search") + a.text);
      else {
        setTab("search");
        setFilter("search", a.text);
      }
      queueMicrotask(() => focusBox(false));
      return;
    case "move":
      moveSelection(tab(), a.by);
      return;
    case "tab":
      setTab(a.tab);
      return;
    case "focusSearch":
      setTab("search");
      queueMicrotask(() => focusBox(true));
      return;
    case "focusFilter":
      focusBox(true);
      return;
    case "help":
      setHelpOpen(true);
      return;
    case "clear":
      // The box first, then the focus, then the marks.
      if (filter(tab())) setFilter(tab(), "");
      else if (document.activeElement === ui.searchInput) ui.list?.focus();
      else if (marks(tab()).size) clearMarks(tab());
      return;
    case "group":
      if (tab() === "large") setGroupMode(nextGroupMode(groupMode()));
      return;
    case "reveal": {
      // Tipos opens the line and Carpetas goes into a folder; a file shows in Explorer.
      const own = activators[tab()];
      if (own) own();
      else revealSelected(tab());
      return;
    }
    case "open":
      openSelected(tab());
      return;
    case "mark":
      // Proyectos acts on a project or a folder at a time, not on marks.
      if (markers[tab()]) markers[tab()]!();
      else if (tab() !== "projects") markSelected(tab());
      return;
    case "recycle":
      if (recyclers[tab()]) recyclers[tab()]!();
      else void recycleFrom(tab());
      return;
    case "up":
      (tab() === "map" ? mapNav : folderNav).up?.();
      return;
    default:
      return;
  }
}

function onKey(e: KeyboardEvent) {
  if (e.defaultPrevented || pendingConfirm() || firstRun() || pickerOpen()) return;
  if (helpOpen()) {
    if (e.key === "Escape" || e.key === "?") {
      e.preventDefault();
      setHelpOpen(false);
    }
    return;
  }
  if (changelogOpen()) {
    if (e.key === "Escape") {
      e.preventDefault();
      setChangelogOpen(false);
    }
    return;
  }
  const active = document.activeElement;
  const inBox = active === ui.searchInput;
  // Other text fields (none yet) keep their keys.
  if (!inBox && active instanceof HTMLElement && active.matches("input, textarea, select, [contenteditable]")) return;
  const a = resolveKey({ key: e.key, ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey }, inBox ? "search" : "list", tab());
  if (a.type === "none") return;
  e.preventDefault();
  act(a);
}

export default function App() {
  // The engine compacts an index only when nothing is marked (a compaction would drop the marks).
  createEffect(anyMarked, (m) => void api.setMarked(m).catch(() => {}));
  // Nothing is drawn until the first status arrives (it says whether this is the first run).
  const [loaded, setLoaded] = createSignal(false);

  onSettled(() => {
    const unlisten = [
      api.onIndexProgress((s) => {
        // Late events of a volume that was just deselected are ignored.
        const info = volumeInfos().find((v) => v.letter === s.letter);
        if (info && !info.selected) return;
        // Updater form: two events in one tick must both land (a plain read still sees the last flushed value).
        let becameReady = false;
        setStatuses((prev) => {
          becameReady = s.phase === "ready" && prev[s.letter]?.phase !== "ready";
          return { ...prev, [s.letter]: s };
        });
        if (becameReady) setIndexTick((n) => n + 1);
      }),
      api.onIndexChanged((c) => {
        // A replaced index: that volume's row keys are other files now (its marks and Carpetas' folder go).
        if (c.reset) handleReset(c.letter);
        else setIndexTick((n) => n + 1);
      }),
    ];
    homeDir()
      .then(setHome)
      .catch(() => {});
    refreshVolumes()
      .catch(() => {})
      .finally(() => setLoaded(true));
    window.addEventListener("keydown", onKey);
    return () => {
      unlisten.forEach((p) => p.then((f) => f()));
      window.removeEventListener("keydown", onKey);
    };
  });

  const gridData = createMemo<GridData>(() => {
    const f = folderInfo();
    // Carpetas: the folder shown is the whole grid, with no free space.
    if (tab() === "folders" && f) return { byCat: f.byCat, capacity: f.alloc, used: f.alloc, indexed: f.alloc, withFree: false, scanning: false };
    const m = mapInfo();
    if (tab() === "map" && m) return { byCat: m.byCat, capacity: m.alloc, used: m.alloc, indexed: m.alloc, withFree: false, scanning: false };
    const s = headerStatus();
    if (!s) return { byCat: [], capacity: 0, used: 0, indexed: 0, withFree: true, scanning: false };
    const scanning = s.phase !== "ready" && s.phase !== "error";
    return { byCat: s.byCat, capacity: s.capacity, used: Math.max(0, s.capacity - s.free), indexed: s.bytes, withFree: true, scanning };
  });

  const pick = (cat: number) => setFilter(tab(), toggleTipo(filter(tab()), cat));
  const isActive = (cat: number) => hasTipo(filter(tab()), cat);

  const choose = async (letters: string[]) => {
    await api.setVolumes(letters);
    await refreshVolumes();
    setFirstRun(false);
    setPickerOpen(false);
  };

  return (
    <>
      <TitleBar tabs={loaded() && !firstRun()} />
      <Show
        when={loaded() && !firstRun()}
        fallback={
          <Show when={loaded() && volumeInfos().length > 0}>
            <DrivePicker volumes={volumeInfos()} firstRun onDone={choose} onCancel={() => {}} />
          </Show>
        }
      >
        <main class="content">
          <Header />
          <Grid data={gridData()} onPick={pick} />
          <Legend data={gridData()} active={isActive} onPick={pick} />
          <DiskCards />
          <Switch fallback={<div class="tab-body placeholder">{t("Próximamente")}</div>}>
            <Match when={tab() === "search"}>
              <SearchTab />
            </Match>
            <Match when={tab() === "large"}>
              <LargeTab />
            </Match>
            <Match when={tab() === "folders"}>
              <FoldersTab />
            </Match>
            <Match when={tab() === "types"}>
              <TypesTab />
            </Match>
            <Match when={tab() === "projects"}>
              <ProjectsTab />
            </Match>
            <Match when={tab() === "apps"}>
              <AppsTab />
            </Match>
            <Match when={tab() === "cleanup"}>
              <CleanupTab />
            </Match>
            <Match when={tab() === "map"}>
              <MapTab />
            </Match>
          </Switch>
        </main>
        <ShortcutBar />
        <Show when={pickerOpen()}>
          <DrivePicker volumes={volumeInfos()} firstRun={false} onDone={choose} onCancel={() => setPickerOpen(false)} />
        </Show>
      </Show>
      <HelpOverlay />
      <Show when={changelogOpen()}>
        <ChangelogModal current={appVersion} />
      </Show>
      <ToastHost />
      <ConfirmModal />
    </>
  );
}
