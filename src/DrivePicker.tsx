import { createSignal, For, onSettled, Show, untrack } from "solid-js";
import { formatSize } from "./format";
import { t } from "./i18n";
import type { VolumeInfo } from "./model";

/**
 * Which volumes to index. On the first run it takes the whole window; later it opens from the volume
 * menu and can be cancelled. It starts from the current selection (the first time: C: plus the cloud
 * drives), and «Empezar» hands the chosen letters to `set_volumes`.
 */
export function DrivePicker(props: { volumes: VolumeInfo[]; firstRun: boolean; onDone: (letters: string[]) => void | Promise<void>; onCancel: () => void }) {
  // Seeded once from the selection when the picker opens: a later `volumes()` refresh must not undo the user's clicks.
  const [chosen, setChosen] = createSignal<Set<string>>(untrack(() => new Set(props.volumes.filter((v) => v.selected).map((v) => v.letter))));
  const [busy, setBusy] = createSignal(false);
  let start!: HTMLButtonElement;

  const toggle = (letter: string) =>
    setChosen((prev) => {
      const next = new Set(prev);
      next.has(letter) ? next.delete(letter) : next.add(letter);
      return next;
    });

  const go = async () => {
    if (busy() || chosen().size === 0) return;
    setBusy(true);
    try {
      // Keep the machine's order (C: before G:).
      await props.onDone(props.volumes.filter((v) => chosen().has(v.letter)).map((v) => v.letter));
    } finally {
      setBusy(false);
    }
  };

  onSettled(() => start?.focus());

  return (
    <div class={["picker", { overlay: !props.firstRun }]}>
      <div class="picker-body">
        <h1>{props.firstRun ? t("Elegí qué discos mirar") : t("Discos")}</h1>
        <p class="picker-intro">{t("AlphaDisk lee la lista de archivos de los discos que marques. Lo podés cambiar después desde el selector de arriba.")}</p>
        <div class="picker-list" role="group">
          <For each={props.volumes}>
            {(v) => {
              const on = () => chosen().has(v.letter);
              const used = () => (v.capacity > 0 ? ((v.capacity - v.free) / v.capacity) * 100 : 0);
              return (
                <button class={["drive", { on: on() }]} role="checkbox" aria-checked={on() ? "true" : "false"} onClick={() => toggle(v.letter)}>
                  <span class="check" aria-hidden="true">
                    <svg viewBox="0 0 12 12" width="12" height="12"><path d="M2.5 6.2l2.3 2.3 4.7-4.9" /></svg>
                  </span>
                  <span class="drive-letter">{v.letter}</span>
                  <span class="drive-text">
                    <span class="drive-name">
                      {v.label || t("Disco local")}
                      <span class="drive-fs">{v.fs}</span>
                    </span>
                    <Show when={!v.cloud} fallback={<span class="drive-note">{t("nube · solo búsqueda")}</span>}>
                      <span class="drive-use">
                        <span style={{ width: `${used()}%` }} />
                      </span>
                    </Show>
                  </span>
                  <span class="drive-size">
                    <Show when={!v.cloud}>
                      <span class="drive-cap">{formatSize(v.capacity)}</span>
                      <span class="drive-free">{t("{size} libres", { size: formatSize(v.free) })}</span>
                    </Show>
                  </span>
                </button>
              );
            }}
          </For>
        </div>
        <div class="picker-actions">
          <button class="btn primary" ref={start} disabled={busy() || chosen().size === 0} onClick={go}>
            {props.firstRun ? t("Empezar") : t("Guardar")}
          </button>
          <Show when={!props.firstRun}>
            <button class="btn" onClick={() => props.onCancel()}>
              {t("Cancelar")}
            </button>
          </Show>
        </div>
      </div>
    </div>
  );
}
