import { createEffect, createSignal, For, onCleanup, Show } from "solid-js";
import * as api from "./api";
import { DiskCards } from "./DiskCards";
import { formatCount, formatSize } from "./format";
import { t } from "./i18n";
import { isWindows } from "./platform";
import { TABS, type Crumb, type VolumeStatus } from "./model";
import { elevated, filter, folderInfo, folderNav, headerLetter, headerStatus, mapInfo, mapNav, setFilter, setHeaderChoice, setPickerOpen, setStatuses, setVolumeInfos, tab, ui, volumeInfos } from "./store";

/**
 * Without admin the volumes are walked folder by folder (slow mode). The button asks Windows for admin:
 * if accepted, an elevated window replaces this one; if not, nothing changes.
 */
function SlowMode() {
  const [busy, setBusy] = createSignal(false);
  const go = async () => {
    if (busy()) return;
    setBusy(true);
    try {
      await api.elevate();
    } catch {
      // The relaunch failed: stay in slow mode, as when the prompt is cancelled.
    } finally {
      setBusy(false);
    }
  };
  return (
    <div class="slow-mode">
      <span>{t("Modo lento (sin admin)")}</span>
      <button class="text-btn" tabIndex={-1} disabled={busy()} onMouseDown={(e) => e.preventDefault()} onClick={go}>
        {t("Abrir como admin")}
      </button>
    </div>
  );
}

/** «Analizando… 896.109 archivos · 270 GB», «Al día», or what went wrong. */
function StatusLine(props: { s: VolumeStatus }) {
  const s = () => props.s;
  return (
    <div class="status-line">
      <Show
        when={s().phase === "ready"}
        fallback={
          <Show
            when={s().phase === "error"}
            fallback={
              <>
                <span>{t("Analizando… {files} archivos · {size}", { files: formatCount(s().files), size: formatSize(s().bytes) })}</span>
                {/* A saved index (or one that lost live changes) stays on screen while a pass replaces it. */}
                <Show when={s().stale}>
                  <span class="status-stale">{t("puede estar desactualizado")}</span>
                </Show>
              </>
            }
          >
            <span class="dot error" />
            <span>{t("No se pudo leer {letter}: {error}", { letter: s().letter, error: s().error ?? "" })}</span>
            {/* A drive that went away keeps its last index on screen until it comes back. */}
            <Show when={s().stale}>
              <span class="status-stale">{t("puede estar desactualizado")}</span>
            </Show>
          </Show>
        }
      >
        <Show when={s().upToDate} fallback={<><span class="dot idle" /><span>{t("Indexado, sin cambios en vivo")}</span></>}>
          <span class="dot ok" />
          <span>{t("Al día")}</span>
        </Show>
        <span class="status-files">{t("{files} archivos", { files: formatCount(s().files) })}</span>
      </Show>
    </div>
  );
}

/** Volume selector: the indexed local volumes, the rest of the local ones, and the drive picker. */
function VolumeMenu() {
  const [open, setOpen] = createSignal(false);
  let root!: HTMLDivElement;

  const close = () => setOpen(false);
  // While open: a click outside or Esc closes it (Esc never reaches the app's shortcuts).
  createEffect(() => {
    if (!open()) return;
    const onDoc = (e: MouseEvent) => !root.contains(e.target as Node) && close();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      close();
    };
    document.addEventListener("mousedown", onDoc);
    window.addEventListener("keydown", onKey, { capture: true });
    onCleanup(() => {
      document.removeEventListener("mousedown", onDoc);
      window.removeEventListener("keydown", onKey, { capture: true });
    });
  });

  const locals = () => volumeInfos().filter((v) => !v.cloud);

  const choose = async (letter: string, selected: boolean) => {
    close();
    setHeaderChoice(letter);
    if (selected) return;
    // A local volume that is not indexed yet: add it to the selection.
    const letters = [...volumeInfos().filter((v) => v.selected).map((v) => v.letter), letter];
    await api.setVolumes(letters);
    const [st, vols] = await Promise.all([api.status(), api.volumes()]);
    setVolumeInfos(vols);
    setStatuses(Object.fromEntries(st.volumes.map((v) => [v.letter, v])));
  };

  return (
    <div class="volmenu" ref={root}>
      <button class="volbtn" tabIndex={-1} onMouseDown={(e) => e.preventDefault()} onClick={() => setOpen(!open())} aria-haspopup="menu" aria-expanded={open()}>
        {headerLetter() ?? "—"}
        <svg viewBox="0 0 10 10" width="9" height="9"><path d="M2 3.5l3 3 3-3" /></svg>
      </button>
      <Show when={open()}>
        <div class="menu" role="menu">
          <For each={locals()}>
            {(v) => (
              <button class="menu-item" role="menuitem" onMouseDown={(e) => e.preventDefault()} onClick={() => choose(v.letter, v.selected)}>
                <span class="menu-check">{v.letter === headerLetter() ? "✓" : ""}</span>
                <span class="menu-letter">{v.letter}</span>
                <span class="menu-label">{v.label || t("Disco local")}</span>
                <span class="menu-meta">{v.selected ? t("{size} libres", { size: formatSize(v.free) }) : t("sin indexar")}</span>
              </button>
            )}
          </For>
          <button
            class="menu-item menu-foot"
            role="menuitem"
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              close();
              setPickerOpen(true);
            }}
          >
            {t("Elegir discos…")}
          </button>
        </div>
      </Show>
    </div>
  );
}

/** Where Carpetas or the Mapa is: the volume and its folders as plain links with a faint chevron; the last one is the folder shown. */
function Breadcrumbs(props: { crumbs: Crumb[]; go?: (id: number) => void }) {
  // A deep path keeps the volume and the last three steps; what is between collapses into «…».
  const shown = () => {
    const c = props.crumbs;
    return c.length > 5 ? [c[0], null, ...c.slice(-3)] : c;
  };
  return (
    <nav class="crumbs" aria-label={t("Ruta")}>
      <For each={shown()}>
        {(c, i) => (
          <>
            <Show when={i() > 0}>
              <svg class="crumb-sep" viewBox="0 0 10 10" width="8" height="8" aria-hidden="true">
                <path d="M3 1.5l3.5 3.5L3 8.5" />
              </svg>
            </Show>
            <Show when={c} fallback={<span class="crumb-gap">…</span>}>
              {(c) => (
                <button
                  class="crumb"
                  classList={{ current: c().id === props.crumbs[props.crumbs.length - 1].id }}
                  tabIndex={-1}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => props.go?.(c().id)}
                >
                  {c().name}
                </button>
              )}
            </Show>
          </>
        )}
      </For>
    </nav>
  );
}

/**
 * Tab title, the big figures (in Buscar every local disk, elsewhere the total of the header volume) and the indexing
 * status on the left; free space, the volume selector and the top box (search in Buscar, filter elsewhere) on the right.
 */
export function Header() {
  const title = () => t(TABS.find((x) => x.id === tab())!.title);
  const used = () => {
    // Carpetas and the Mapa: the folder shown, not the whole volume.
    const f = folderInfo();
    if (tab() === "folders" && f) return f.alloc;
    const m = mapInfo();
    if (tab() === "map" && m) return m.alloc;
    const s = headerStatus();
    return s ? Math.max(0, s.capacity - s.free) : 0;
  };

  return (
    <section class="header">
      <div class="header-main">
        <div class="header-title">
          <span>{title()}</span>
          <Show when={tab() === "folders" && folderInfo()}>{(f) => <Breadcrumbs crumbs={f().crumbs} go={folderNav.go} />}</Show>
          <Show when={tab() === "map" && mapInfo()}>{(m) => <Breadcrumbs crumbs={m().crumbs} go={mapNav.go} />}</Show>
        </div>
        <Show when={tab() === "search"}>
          <DiskCards />
        </Show>
        <div class="header-figures">
          <Show when={tab() !== "search"}>
            <div class="total">{formatSize(used())}</div>
          </Show>
          <Show when={headerStatus()}>{(s) => <StatusLine s={s()} />}</Show>
          {/* Linux has no fast mode: every volume is walked as the user, so there is nothing to ask for. */}
          <Show when={isWindows() && !elevated()}>
            <SlowMode />
          </Show>
        </div>
      </div>
      <div class="header-side">
        <div class="header-volume">
          {/* Buscar already shows it in big. */}
          <Show when={tab() !== "search" && headerStatus()}>{(s) => <span class="free">{t("{size} libres", { size: formatSize(s().free) })}</span>}</Show>
          <VolumeMenu />
        </div>
        {/* The Mapa has no list to filter: the box keeps its place (the header does not jump) but is not there. */}
        <label class="searchbox" classList={{ away: tab() === "map" }}>
          <svg class="searchbox-icon" viewBox="0 0 16 16" width="15" height="15" aria-hidden="true">
            <circle cx="7" cy="7" r="4.5" />
            <path d="M10.5 10.5l3 3" />
          </svg>
          <input
            ref={(el) => (ui.searchInput = el)}
            type="text"
            spellcheck={false}
            autocomplete="off"
            placeholder={tab() === "search" ? t("Buscar en todo el disco") : t("Filtrar esta lista")}
            value={filter(tab())}
            onInput={(e) => setFilter(tab(), e.currentTarget.value)}
          />
        </label>
      </div>
    </section>
  );
}
