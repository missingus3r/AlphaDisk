import { For } from "solid-js";
import { t } from "./i18n";
import { barShortcuts } from "./keys";
import { tab } from "./store";

/** The bottom bar: key caps and what they do in the tab on screen, like the reference capture. */
export function ShortcutBar() {
  return (
    <footer class="shortcuts">
      <For each={barShortcuts(tab())}>
        {(s) => (
          <span class="shortcut">
            <kbd>{t(s.keys)}</kbd>
            {t(s.label)}
          </span>
        )}
      </For>
    </footer>
  );
}
