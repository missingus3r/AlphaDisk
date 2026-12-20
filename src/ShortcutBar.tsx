import { createSignal, For, onSettled, Show } from "solid-js";
import { version } from "../package.json";
import { t } from "./i18n";
import { barShortcuts } from "./keys";
import { setChangelogOpen, tab } from "./store";
import { appInfo, versionTooltip, type AppInfo } from "./widgets/appInfo";
import { UpdateNotice } from "./widgets/UpdateNotice";

/** The bottom bar: key caps and what they do in the tab on screen; version (with build tooltip) and «Novedades» at the right
 * (with the update notice floating above them). */
export function ShortcutBar() {
  const [info, setInfo] = createSignal<AppInfo | null>(null);
  onSettled(() => {
    let alive = true;
    void appInfo().then((i) => {
      if (alive) setInfo(i);
    });
    return () => {
      alive = false;
    };
  });

  const shownVersion = () => info()?.version ?? version;
  const dirty = () => !!info()?.commit.endsWith("+");
  const versionTitle = () => {
    const i = info();
    return i ? `${versionTooltip(i)}\n\n${t("Clic: ver novedades")}` : `AlphaDisk ${version}\n\n${t("Clic: ver novedades")}`;
  };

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
      <span class="footer-right">
        <button
          type="button"
          class="app-version"
          tabindex={-1}
          title={versionTitle()}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => setChangelogOpen(true)}
        >
          v{shownVersion()}
          <Show when={dirty()}>
            <span class="dirty">+</span>
          </Show>
        </button>
        <button
          type="button"
          class="app-version news"
          tabindex={-1}
          title={t("Novedades: qué trae cada versión (sus commits)")}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => setChangelogOpen(true)}
        >
          ✦ {t("Novedades")}
        </button>
      </span>
    </footer>
  );
}
