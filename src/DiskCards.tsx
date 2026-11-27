import { Index, onCleanup, onMount, Show } from "solid-js";
import * as api from "./api";
import { diskCards, freeLevel, freePercent, type DiskCard } from "./disks";
import { formatSize } from "./format";
import { t } from "./i18n";
import { headerLetter, setHeaderChoice, setVolumeInfos, statuses, volumeInfos } from "./store";

/** Free space of the disks that are not indexed only comes with `volumes()`: read it again this often. */
const VOLUMES_MS = 60_000;

/**
 * A row of the table: the disk, then its total, used, free and percent free side by side like widgets (the
 * columns line up with the other rows), and under the figures a thin bar of what is used.
 */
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
      <span class="disk-fig">{formatSize(c().capacity)}</span>
      <span class="disk-fig">{formatSize(c().used)}</span>
      <span class="disk-fig">{formatSize(c().free)}</span>
      <span class={`disk-fig disk-free ${level()}`}>
        <span class="disk-dot" />
        {t("{n} %", { n: freePercent(c().free, c().capacity) })}
      </span>
      <span class="disk-bar" aria-hidden="true">
        <span class={`disk-fill ${level()}`} style={{ width: `${usedShare()}%` }} />
      </span>
    </button>
  );
}

/** Every tab's header: «Todos» and every local disk (Drive adds no room of its own), one row each, under one line of labels. */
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
      <div class="disks-head" aria-hidden="true">
        <span />
        <span>{t("Total")}</span>
        <span>{t("Usado")}</span>
        <span>{t("Libre")}</span>
        <span>{t("% libre")}</span>
      </div>
      {/* By position: the statuses change many times a second while indexing, and the rows stay put. */}
      <Index each={diskCards(volumeInfos(), statuses())}>{(c) => <Disk c={c()} />}</Index>
    </div>
  );
}
