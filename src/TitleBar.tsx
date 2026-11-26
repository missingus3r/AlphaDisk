import { getCurrentWindow } from "@tauri-apps/api/window";
import { For } from "solid-js";
import { t } from "./i18n";
import { TABS } from "./model";
import { setTab, tab } from "./store";

/** Keeps the focus where it was (search box or list): the title bar is mouse-only. */
const keepFocus = (e: MouseEvent) => e.preventDefault();

/**
 * Frameless window bar: tabs as text on the left, drag zone, flat window buttons on the right.
 * `tabs` false hides the tabs (first run: the drive picker owns the window).
 */
export function TitleBar(props: { tabs: boolean }) {
  const win = getCurrentWindow();
  return (
    <header class="titlebar" data-tauri-drag-region>
      <nav class="tabs" data-tauri-drag-region>
        <For each={props.tabs ? TABS : []}>
          {(item, i) => (
            <button
              class="tab"
              classList={{ active: tab() === item.id }}
              tabIndex={-1}
              onMouseDown={keepFocus}
              onClick={() => setTab(item.id)}
              aria-current={tab() === item.id ? "page" : undefined}
            >
              {/* data-text reserves the bold width, so the tabs never shift when one becomes active. */}
              <span class="tab-label" data-text={t(item.label)}>
                {t(item.label)}
              </span>
              <span class="tab-num">{i() + 1}</span>
            </button>
          )}
        </For>
      </nav>
      <div class="titlebar-spacer" data-tauri-drag-region />
      <button class="winbtn" tabIndex={-1} onMouseDown={keepFocus} title={t("Minimizar")} aria-label={t("Minimizar")} onClick={() => win.minimize()}>
        <svg viewBox="0 0 10 10" width="10" height="10"><path d="M0 5h10" /></svg>
      </button>
      <button class="winbtn" tabIndex={-1} onMouseDown={keepFocus} title={t("Maximizar")} aria-label={t("Maximizar")} onClick={() => win.toggleMaximize()}>
        <svg viewBox="0 0 10 10" width="10" height="10"><path d="M.5.5h9v9h-9z" /></svg>
      </button>
      <button class="winbtn close" tabIndex={-1} onMouseDown={keepFocus} title={t("Cerrar")} aria-label={t("Cerrar")} onClick={() => win.close()}>
        <svg viewBox="0 0 10 10" width="10" height="10"><path d="M0 0l10 10M10 0L0 10" /></svg>
      </button>
    </header>
  );
}
