// Categories as the interface shows them: ids match `Category` in `src-tauri/src/model.rs`.
import { k } from "./i18n";

export interface CategoryInfo {
  id: number;
  /** Legend label (plural). */
  label: string;
  /** Row tag (singular, short). */
  tag: string;
  color: string;
  /** Value for `tipo:` in the search syntax (see `category_of` in query.rs). */
  query: string;
  /** 16×16 stroke icon (SVG path data). */
  icon: string;
}

export const CATEGORIES: CategoryInfo[] = [
  { id: 0, label: k("Video y audio"), tag: k("Video"), color: "#A855F7", query: "video", icon: "M5 3.5v9l7.5-4.5z" },
  { id: 1, label: k("Imágenes"), tag: k("Imagen"), color: "#EC4899", query: "imagenes", icon: "M2.5 12.5l3.5-4.5 2.5 3 2-2.5 3 4M2.5 3.5h11v9h-11zM10.5 6.5h.01" },
  { id: 2, label: k("Documentos"), tag: k("Documento"), color: "#EAB308", query: "documentos", icon: "M4 2.5h5.5l2.5 2.5v8.5h-8zM6 8h4M6 10.5h4" },
  { id: 3, label: k("Desarrollo"), tag: k("Desarrollo"), color: "#22C55E", query: "desarrollo", icon: "M6 4.5l-3.5 3.5 3.5 3.5M10 4.5l3.5 3.5-3.5 3.5" },
  { id: 4, label: k("Modelos IA"), tag: k("Modelo IA"), color: "#F97316", query: "modelos", icon: "M8 2v12M2 8h12M4 4l8 8M12 4l-8 8" },
  { id: 5, label: k("Apps"), tag: k("App"), color: "#38BDF8", query: "apps", icon: "M3 3h4v4h-4zM9 3h4v4h-4zM3 9h4v4h-4zM9 9h4v4h-4z" },
  { id: 6, label: k("Datos de apps"), tag: k("Datos de app"), color: "#6366F1", query: "datos", icon: "M3 4c0-2 10-2 10 0v8c0 2-10 2-10 0zM3 4c0 2 10 2 10 0M3 8c0 2 10 2 10 0" },
  { id: 7, label: k("Comprimidos"), tag: k("Comprimido"), color: "#14B8A6", query: "comprimidos", icon: "M2.5 5l5.5-2.5 5.5 2.5v6l-5.5 2.5-5.5-2.5zM2.5 5l5.5 2.5 5.5-2.5M8 7.5v6" },
  { id: 8, label: k("Sistema"), tag: k("Sistema"), color: "#64748B", query: "sistema", icon: "M8 5.5a2.5 2.5 0 100 5 2.5 2.5 0 000-5zM8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4" },
  { id: 9, label: k("Otros"), tag: k("Otro"), color: "#8B8B93", query: "otros", icon: "M4 2.5h5.5l2.5 2.5v8.5h-8z" },
];

/** Grid states. */
export const ANALYZING_COLOR = "#3F3F46";
export const FREE_COLOR = "#1E1E22";

export const FOLDER_ICON = "M2 4.5h4.5l1.5 1.5h6v7h-12z";

export function category(id: number): CategoryInfo {
  return CATEGORIES[id] ?? CATEGORIES[9];
}

const words = (text: string) => text.trim().split(/\s+/).filter(Boolean);
const tipoToken = (id: number) => `tipo:${category(id).query}`;

/** Whether the text filters by this category (`tipo:<cat>`). */
export function hasTipo(text: string, id: number): boolean {
  const token = tipoToken(id);
  return words(text).some((w) => w.toLowerCase() === token);
}

/**
 * Adds `tipo:<cat>` to a search or filter text, or takes it out when it is already there
 * (a click on the grid or the legend toggles that category).
 */
export function toggleTipo(text: string, id: number): string {
  const token = tipoToken(id);
  const ws = words(text);
  return (hasTipo(text, id) ? ws.filter((w) => w.toLowerCase() !== token) : [...ws, token]).join(" ");
}
