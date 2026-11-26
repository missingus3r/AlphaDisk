import { For, Show } from "solid-js";
import { t } from "./i18n";
import { SHORTCUTS } from "./keys";
import { helpOpen, setHelpOpen } from "./store";

/** Every shortcut of `keys.ts`. Opens with `?`; Esc, `?` or a click outside close it (App handles the keys). */
export function HelpOverlay() {
  return (
    <Show when={helpOpen()}>
      <div class="modal-backdrop" role="dialog" aria-modal="true" aria-label={t("Atajos de teclado")} onMouseDown={(e) => e.target === e.currentTarget && setHelpOpen(false)}>
        <div class="help">
          <h2>{t("Atajos de teclado")}</h2>
          <dl class="help-list">
            <For each={SHORTCUTS}>
              {(s) => (
                <>
                  <dt>
                    <For each={s.keys}>{(key) => (key === "…" ? <span class="help-range">–</span> : <kbd>{t(key)}</kbd>)}</For>
                  </dt>
                  <dd>{t(s.label)}</dd>
                </>
              )}
            </For>
          </dl>
        </div>
      </div>
    </Show>
  );
}
