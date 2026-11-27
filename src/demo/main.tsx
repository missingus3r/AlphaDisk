// Demo entry for the README screenshots: the real frontend with the Tauri IPC mocked and synthetic data.
// Open `demo.html?tab=search&q=tipo:video` (see scripts/screenshots.mjs). Nothing here ships with the app.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { render } from "solid-js/web";
import App from "../App";
import { TAB_IDS, type SortKey, type TabId } from "../model";
import { setFilter, setFolderPos, setSearchSort, setTab } from "../store";
import "../styles.css";
import { APPS, cleanupOf, folderIdByPath, folderPage, HOME, LARGE_ALL_TOTAL, largeRows, mapPage, projectsOf, searchRows, statusOf, typesOf, VOLUMES } from "./data";

const params = new URLSearchParams(location.search);
const indexing = params.has("indexing");

let lastSearch: { gen: number; rows: ReturnType<typeof searchRows> } = { gen: 0, rows: [] };
const unhandled: string[] = [];
(window as unknown as { __unhandled: string[] }).__unhandled = unhandled;

type Args = Record<string, unknown>;
function handler(cmd: string, payload?: unknown): unknown {
  const a = payload as Args | undefined;
  switch (cmd) {
    case "plugin:path|resolve_directory":
      return HOME;
    case "volumes":
      // `one`: a computer with a single local disk (no «Todos» row).
      return params.has("one") ? VOLUMES.filter((v) => v.letter !== "D:") : VOLUMES;
    case "status":
      return statusOf(indexing);
    case "update_status":
    case "set_volumes":
    case "set_marked":
    case "open_path":
    case "reveal_path":
    case "open_recycle_bin":
    case "open_apps_settings":
      return null;
    case "elevate":
      return true;
    case "search": {
      const rows = searchRows(String(a?.q ?? ""), String(a?.sort ?? "match"));
      lastSearch = { gen: lastSearch.gen + 1, rows };
      return { gen: lastSearch.gen, total: rows.length, rows: rows.slice(0, 200) };
    }
    case "page":
      return a?.gen === lastSearch.gen ? lastSearch.rows.slice(Number(a.offset), Number(a.offset) + Number(a.limit)) : [];
    case "large": {
      const filter = String(a?.filter ?? "");
      const rows = largeRows(String(a?.letter), filter);
      return { total: filter.trim() ? rows.length : LARGE_ALL_TOTAL, rows: rows.slice(Number(a?.offset ?? 0), Number(a?.offset ?? 0) + Number(a?.limit ?? 200)) };
    }
    case "top_files":
      return largeRows(String(a?.letter), "").slice(0, Number(a?.limit ?? 100));
    case "types":
      return typesOf();
    case "folder":
      return folderPage((a?.id as number | null) ?? null, String(a?.filter ?? ""));
    case "treemap":
      return mapPage((a?.id as number | null) ?? null);
    case "projects":
      return projectsOf(String(a?.filter ?? ""));
    case "cleanup":
      return cleanupOf(String(a?.filter ?? ""));
    case "apps":
      return APPS;
    case "check_protected":
      return [];
    case "recycle":
      return { recycled: [], failed: [], blocked: [], deleted: [], unconfirmed: [] };
    default:
      unhandled.push(cmd);
      console.error("demo: unhandled IPC command", cmd);
      return null;
  }
}

mockWindows("main");
mockIPC(handler, { shouldMockEvents: true });

// State to show, from the URL.
const tab = (params.get("tab") ?? "search") as TabId;
if (TAB_IDS.includes(tab)) setTab(tab);
const q = params.get("q");
if (q) setFilter(tab, q);
const sort = params.get("sort");
if (sort) setSearchSort(sort as SortKey);
const folder = params.get("folder");
if (folder) {
  const id = folderIdByPath(folder);
  if (id !== undefined) setFolderPos({ letter: "C:", epoch: 1, id });
}

render(() => <App />, document.getElementById("root")!);

// `click=selector@text;selector@text`: clicks the first element of each selector whose text contains `text`
// (opens a project, a group, a category), waiting for it to appear.
const clicks = (params.get("click") ?? "").split(";").filter(Boolean);
(async () => {
  for (const spec of clicks) {
    const [sel, text = ""] = spec.split("@");
    for (let i = 0; i < 100; i++) {
      const el = [...document.querySelectorAll<HTMLElement>(sel)].find((e) => (e.textContent ?? "").includes(text));
      if (el) {
        el.click();
        break;
      }
      await new Promise((r) => setTimeout(r, 50));
    }
  }
})();
