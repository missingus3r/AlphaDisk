import { isWindows } from "../platform";
import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import { reveal } from "../actions";
import * as api from "../api";
import { abbreviatePath, formatCount, formatSize } from "../format";
import { t } from "../i18n";
import type { AppRow } from "../model";
import { activators, filter, headerLetter, home, indexTick, lists, statuses, volumeReset, ui } from "../store";
import { toast } from "../widgets/toast";

/** Sizes come from the indexes, which change all the time: refresh no faster than this. */
const REFRESH_MS = 4000;

const searchable = (a: AppRow) => `${a.name} ${a.publisher ?? ""}`.toLowerCase();

/**
 * Apps: the programs Windows lists as installed, largest first. Enter shows a program's folder in Explorer;
 * «Desinstalar» opens Settings › Apps, where Windows does the uninstalling.
 */
export function AppsTab() {
  const list = lists.apps;
  const [data, setData] = createSignal<AppRow[]>([]);
  const [loaded, setLoaded] = createSignal(false);
  let seq = 0;
  let body: HTMLDivElement | undefined;

  async function load() {
    const my = ++seq;
    try {
      const res = await api.apps();
      if (my === seq) {
        setData(res);
        setLoaded(true);
      }
    } catch {
      if (my === seq) setLoaded(true);
    }
  }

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
      await load();
    } finally {
      refreshing = false;
    }
    if (dirty) refresh();
  }
  onCleanup(() => clearTimeout(timer));

  createEffect(on(headerLetter, () => void load()));
  createEffect(on(indexTick, () => void refresh(), { defer: true }));
  // Sizes come from every volume: any replaced index refreshes them in place.
  createEffect(on(volumeReset, () => void refresh(), { defer: true }));

  const q = () => filter("apps").trim().toLowerCase();
  const rows = createMemo(() => {
    const words = q().split(/\s+/).filter(Boolean);
    return words.length ? data().filter((a) => words.every((w) => searchable(a).includes(w))) : data();
  });

  createEffect(() => {
    list.setCount(rows().length);
    if (list.selected() >= rows().length) list.setSelected(Math.max(0, rows().length - 1));
  });
  createEffect(
    on(
      () => list.selected(),
      (i) => body?.querySelector<HTMLElement>(`[data-i="${i}"]`)?.scrollIntoView({ block: "nearest" }),
      { defer: true },
    ),
  );

  /** Enter: show the program's folder (a program without one does nothing). */
  function activate(i: number) {
    const a = rows()[i];
    if (a?.location) void reveal({ path: a.location, name: a.name, alloc: a.bytes });
  }
  const uninstall = () => void api.openAppsSettings().catch((e) => toast(t(String(e)), { kind: "error" }));

  activators.apps = () => activate(list.selected());
  onCleanup(() => delete activators.apps);

  const indexing = () => Object.values(statuses()).some((s) => s.phase !== "ready" && s.phase !== "error");
  const total = () => rows().reduce((a, r) => a + r.bytes, 0);
  const caption = () => (rows().length === 1 ? t("1 aplicación") : t("{n} aplicaciones", { n: formatCount(rows().length) }));
  const sub = (a: AppRow) => [a.publisher, a.location ? abbreviatePath(a.location, home()) : null].filter(Boolean).join("  ·  ");

  return (
    <div class="tab-body apps-tab">
      <Show
        when={rows().length > 0}
        fallback={
          <div class="empty">
            <Show when={loaded()}>
              <p class="empty-title">{q() ? t("Nada coincide con «{q}»", { q: filter("apps").trim() }) : t("No se encontraron aplicaciones")}</p>
              <p class="empty-note">
                {q()
                  ? t("Probá con menos palabras o sin filtros.")
                  : indexing()
                    ? t("Todavía se está analizando el disco: lo que encuentre aparece cuando termine.")
                    : t("Acá aparecen los programas instalados con lo que ocupan.")}
              </p>
            </Show>
          </div>
        }
      >
        <div class="list-head">
          <span>{caption()}</span>
          <span>{t("{size} en total", { size: formatSize(total()) })}</span>
        </div>
        <div
          class="apps"
          tabIndex={0}
          ref={(e) => {
            body = e;
            ui.list = e;
          }}
        >
          <For each={rows()}>
            {(a, i) => (
              <div class="app-line" classList={{ selected: list.selected() === i() }} data-i={i()} onMouseDown={() => list.setSelected(i())} onDblClick={() => activate(i())}>
                <div class="app-main">
                  <div class="app-name">{a.name}</div>
                  <div class="app-sub">{sub(a)}</div>
                </div>
                <div class="app-date">{a.installDate ?? ""}</div>
                <div class="app-size" classList={{ est: !a.fromIndex }} title={a.fromIndex ? t("Lo que ocupa su carpeta") : isWindows() ? t("Tamaño que declara el instalador") : t("Tamaño que declara el paquete")}>
                  {a.bytes > 0 ? formatSize(a.bytes) : ""}
                </div>
                <div class="app-act">
                  <button class="text-btn" tabIndex={-1} onMouseDown={(e) => e.preventDefault()} onClick={uninstall}>
                    {t("Desinstalar")}
                  </button>
                </div>
              </div>
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}
