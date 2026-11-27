import { Index, onCleanup, onMount, Show } from "solid-js";
import * as api from "./api";
import { diskCards, freeLevel, freePercent, type DiskCard } from "./disks";
import { formatSize } from "./format";
import { t } from "./i18n";
import { headerLetter, setHeaderChoice, setVolumeInfos, statuses, volumeInfos } from "./store";

/** Free space of the disks that are not indexed only comes with `volumes()`: read it again this often. */
const VOLUMES_MS = 60_000;

/** A column of the row: the disk, its total in big, a thin bar of what is used, used, free and the percent free in its color. */
function Disk(props: { c: DiskCard }) {
  const c = () => props.c;
  const level = () => freeLevel(c().free, c().capacity);
  const usedShare = () => (c().capacity > 0 ? Math.min(100, (c().used / c().capacity) * 100) : 0);
  // An indexed disk can be picked: the grid, the legend and the other tabs show it.
  const pick = () => {
    const l = c().letter;
    if (l && c().indexed) setHeaderChoice(l);
  };
  return (
    <button
      class="disk"
      classList={{ pickable: c().indexed, current: !!c().letter && c().letter === headerLetter() }}
      tabIndex={-1}
      onMouseDown={(e) => e.preventDefault()}
      onClick={pick}
    >
      <span class="disk-name">
        <span class="disk-letter">{c().letter ?? t("Todos")}</span>
        <Show when={c().letter}>
          <span class="disk-label">{c().label || t("Disco local")}</span>
        </Show>
      </span>
      <span class="disk-total">{formatSize(c().capacity)}</span>
      <span class="disk-bar" aria-hidden="true">
        <span class={`disk-fill ${level()}`} style={{ width: `${usedShare()}%` }} />
      </span>
      <span class="disk-meta">{t("{size} usados", { size: formatSize(c().used) })}</span>
      <span class="disk-meta">{t("{size} libres", { size: formatSize(c().free) })}</span>
      <span class={`disk-free ${level()}`}>
        <span class="disk-dot" />
        {t("{n} % libre", { n: freePercent(c().free, c().capacity) })}
      </span>
    </button>
  );
}

/** Buscar's header: «Todos» and every local disk in big (Drive adds no room of its own). */
export function DiskCards() {
  onMount(() => {
    const timer = setInterval(() => {
      api
        .volumes()
        .then(setVolumeInfos)
        .catch(() => {});
    }, VOLUMES_MS);
    onCleanup(() => clearInterval(timer));
  });
  return (
    <div class="disks">
      {/* By position: the statuses change many times a second while indexing, and the columns stay put. */}
      <Index each={diskCards(volumeInfos(), statuses())}>{(c) => <Disk c={c()} />}</Index>
    </div>
  );
}
