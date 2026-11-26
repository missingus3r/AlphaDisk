import { For, onCleanup, onMount, Show } from "solid-js";
import { answerConfirm, pendingConfirm } from "./confirm";
import { t } from "../i18n";

/**
 * The `askConfirm` question, with the lines it brings (what will be affected, what stays out). It starts
 * with focus on «Cancelar» (on its only button when it is a notice). While it is open, keys don't reach the
 * shortcuts: Esc cancels, Enter presses the focused button and Tab moves from one button to the other.
 */
export function ConfirmModal() {
  return (
    <Show when={pendingConfirm()}>
      {(p) => {
        let first!: HTMLButtonElement;
        onMount(() => {
          queueMicrotask(() => first?.focus());
          const key = (e: KeyboardEvent) => {
            if (e.key === "Tab") return;
            e.preventDefault();
            e.stopPropagation();
            if (e.key === "Escape") answerConfirm(false);
            else if (e.key === "Enter" || e.key === " ") (document.activeElement as HTMLElement | null)?.closest?.(".confirm-box button")?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
          };
          window.addEventListener("keydown", key, { capture: true });
          onCleanup(() => window.removeEventListener("keydown", key, { capture: true }));
        });
        return (
          <div class="modal-backdrop" role="dialog" aria-modal="true" onMouseDown={(e) => e.target === e.currentTarget && answerConfirm(false)}>
            <div class="confirm-box">
              <p class="confirm-message">{p().message}</p>
              <Show when={p().sections?.length}>
                <div class="confirm-sections">
                  <For each={p().sections}>
                    {(s) => (
                      <div class="confirm-section">
                        <Show when={s.title}>
                          <div class="confirm-section-title">{s.title}</div>
                        </Show>
                        <For each={s.items}>
                          {(d) => (
                            <div class="confirm-line">
                              <span class="confirm-label" title={d.label}>
                                {d.label}
                              </span>
                              <Show when={d.value}>
                                <span class="confirm-value">{d.value}</span>
                              </Show>
                              <Show when={d.note}>
                                <span class="confirm-note">{d.note}</span>
                              </Show>
                            </div>
                          )}
                        </For>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
              <div class="g-actions">
                <Show
                  when={!p().single}
                  fallback={
                    <button class="btn primary" ref={first} onClick={() => answerConfirm(true)}>
                      {p().ok}
                    </button>
                  }
                >
                  <button class="btn" ref={first} onClick={() => answerConfirm(false)}>
                    {t("Cancelar")}
                  </button>
                  <button class="btn danger" onClick={() => answerConfirm(true)}>
                    {p().ok}
                  </button>
                </Show>
              </div>
            </div>
          </div>
        );
      }}
    </Show>
  );
}
