// Keyboard shortcuts → actions (pure: the app decides what each action does).
import { isWindows } from "./platform";
import { k } from "./i18n";
import { TAB_IDS, type TabId } from "./model";

export interface KeyInfo {
  key: string;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
}

export type Action =
  | { type: "none" }
  | { type: "typeToSearch"; text: string }
  | { type: "move"; by: number }
  | { type: "reveal" }
  | { type: "open" }
  | { type: "mark" }
  | { type: "recycle" }
  | { type: "focusFilter" }
  | { type: "focusSearch" }
  | { type: "group" }
  | { type: "help" }
  | { type: "tab"; tab: TabId }
  | { type: "clear" }
  | { type: "up" };

const NONE: Action = { type: "none" };

/**
 * What a key does with the focus on the search box or on the list.
 * - Ctrl+Alt is AltGr on Spanish keyboards (@, #, [ …): never a shortcut.
 * - In the search box letters type; arrows, Enter and Esc still drive the list.
 * - On the list single keys are shortcuts and any other character starts a search.
 */
export function resolveKey(k: KeyInfo, focus: "search" | "list", tab: TabId): Action {
  if (k.ctrl && k.alt) return NONE;
  if (k.ctrl) {
    const key = k.key.toLowerCase();
    if (key === "f" || key === "k") return { type: "focusSearch" };
    if (k.key === "Enter") return { type: "open" };
    return NONE;
  }
  if (k.alt) return NONE;

  switch (k.key) {
    case "ArrowDown":
      return { type: "move", by: 1 };
    case "ArrowUp":
      return { type: "move", by: -1 };
    case "Enter":
      return { type: "reveal" };
    case "Escape":
      // The Mapa has no box to clear: Esc goes up a folder, like Backspace.
      return focus === "list" && tab === "map" ? { type: "up" } : { type: "clear" };
  }
  if (focus === "search") return NONE;

  switch (k.key) {
    case " ":
      return { type: "mark" };
    case "Delete":
      return { type: "recycle" };
    case "/":
      return { type: "focusFilter" };
    case "?":
      return { type: "help" };
    case "c":
    case "C":
      // Only Grandes groups; elsewhere `c` is a letter like any other.
      if (tab === "large") return { type: "group" };
      break;
    case "Backspace":
      return tab === "folders" || tab === "map" ? { type: "up" } : NONE;
  }
  const n = Number(k.key);
  if (k.key.length === 1 && n >= 1 && n <= TAB_IDS.length) return { type: "tab", tab: TAB_IDS[n - 1] };
  // A single printable character (key names like "Shift" or "F5" are longer).
  if ([...k.key].length === 1 && k.key.trim() !== "") return { type: "typeToSearch", text: k.key };
  return NONE;
}

/** Every shortcut, for the help overlay (`keys` are shown as key caps). */
export const SHORTCUTS: { keys: string[]; label: string }[] = [
  { keys: ["↑", "↓"], label: k("Mover la selección") },
  { keys: ["↵"], label: isWindows() ? k("Mostrar en el Explorador") : k("Mostrar en Archivos") },
  { keys: ["Ctrl", "↵"], label: k("Abrir") },
  { keys: [k("espacio")], label: k("Marcar o desmarcar") },
  { keys: [k("supr")], label: k("Mandar lo marcado a la papelera") },
  { keys: ["/"], label: k("Filtrar la lista de la pestaña") },
  { keys: ["c"], label: k("Agrupar por tipo o por carpeta (en Grandes)") },
  { keys: [k("clic")], label: k("Ordenar Buscar por coincidencia, nombre, tamaño, fecha o carpeta (arriba de la lista)") },
  { keys: ["1", "…", String(TAB_IDS.length)], label: k("Cambiar de pestaña") },
  { keys: [k("retroceso")], label: k("Subir a la carpeta de arriba (en Carpetas y en el Mapa)") },
  { keys: ["Esc"], label: k("Limpiar el cuadro de búsqueda (en el Mapa, subir)") },
  { keys: ["Ctrl", "F"], label: k("Ir al buscador (también Ctrl K)") },
  { keys: ["?"], label: k("Mostrar estos atajos") },
  { keys: ["a", "…", "z"], label: k("Desde la lista, cualquier letra empieza a buscar") },
];

/** The bottom bar: the most used ones, short. `tabs`: the only tabs where the key does something; `except`: where it does not. */
const BAR_SHORTCUTS: { keys: string; label: string; tabs?: TabId[]; except?: TabId[] }[] = [
  { keys: "↑↓", label: k("mover"), except: ["map"] },
  { keys: "↵", label: k("mostrar") },
  { keys: k("espacio"), label: k("marcar"), tabs: ["search", "large", "folders", "cleanup"] },
  { keys: k("supr"), label: k("papelera"), tabs: ["search", "large", "folders", "projects", "cleanup", "map"] },
  { keys: "/", label: k("filtrar"), except: ["map"] },
  { keys: "c", label: k("agrupar"), tabs: ["large"] },
  { keys: k("retroceso"), label: k("subir"), tabs: ["map"] },
  { keys: "?", label: k("atajos") },
];

/** The bottom bar of `tab`: only the keys that do something there. */
export const barShortcuts = (tab: TabId) => BAR_SHORTCUTS.filter((s) => (!s.tabs || s.tabs.includes(tab)) && !s.except?.includes(tab));
