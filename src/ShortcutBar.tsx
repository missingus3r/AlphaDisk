import { For } from "solid-js";
import { version } from "../package.json";
import { t } from "./i18n";
import { barShortcuts } from "./keys";
import { tab } from "./store";
import { UpdateNotice } from "./widgets/UpdateNotice";

/** The bottom bar: key caps and what they do in the tab on screen, like the reference capture; the version at the right
 * (with the update notice floating above it). */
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
      <UpdateNotice />
      <span class="app-version">v{version}</span>
    </footer>
  );
}
