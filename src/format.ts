// Sizes, counts, relative dates and short paths, the way the interface shows them.
import { isWindows } from "./platform";
import { lang, t } from "./i18n";

/** Thousands and decimal separators of the current language. */
function separators(): [string, string] {
  return lang() === "en" ? [",", "."] : [".", ","];
}

/** `n` with `decimals` decimals (trailing zeros dropped) and thousands always grouped. */
function formatNumber(n: number, decimals: number): string {
  const [group, dec] = separators();
  const fixed = n.toFixed(decimals);
  let [int, frac = ""] = fixed.split(".");
  frac = frac.replace(/0+$/, "");
  int = int.replace(/\B(?=(\d{3})+(?!\d))/g, group);
  return frac ? `${int}${dec}${frac}` : int;
}

const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];

/** Base 1024: «0 B», «1,5 KB», «54,6 GB», «238 GB» (no decimals from 100 on). */
export function formatSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  let unit = 0;
  let v = bytes;
  while (v >= 1024 && unit < UNITS.length - 1) {
    v /= 1024;
    unit++;
  }
  if (unit === 0) return `${Math.round(v)} B`;
  let decimals = v >= 100 ? 0 : 1;
  // 1023,96 KB would round to «1.024 KB»: show it as the next unit instead.
  if (Number(v.toFixed(decimals)) >= 1024 && unit < UNITS.length - 1) {
    v /= 1024;
    unit++;
    decimals = 1;
  }
  return `${formatNumber(v, decimals)} ${UNITS[unit]}`;
}

/** «896.109» */
export function formatCount(n: number): string {
  return formatNumber(Math.round(n), 0);
}

const DAY_MS = 86_400_000;

/** Local midnight of a unix time (seconds), in milliseconds. */
function dayStart(unix: number): number {
  const d = new Date(unix * 1000);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

/** «hoy», «ayer», «hace 2 días», «hace 1 semana», «hace 5 meses», «hace 3 años». Calendar days, local time. */
export function formatRelative(mtime: number, now: number): string {
  // Math.round absorbs the 23 or 25 hour days of daylight saving changes.
  const days = Math.round((dayStart(now) - dayStart(mtime)) / DAY_MS);
  if (days <= 0) return t("hoy");
  if (days === 1) return t("ayer");
  if (days < 7) return t("hace {n} días", { n: days });
  if (days < 30) {
    const w = Math.floor(days / 7);
    return w === 1 ? t("hace 1 semana") : t("hace {n} semanas", { n: w });
  }
  if (days < 365) {
    const m = Math.floor(days / 30);
    return m === 1 ? t("hace 1 mes") : t("hace {n} meses", { n: m });
  }
  const y = Math.floor(days / 365);
  return y === 1 ? t("hace 1 año") : t("hace {n} años", { n: y });
}

/** The user folder becomes `~`: «C:\Users\usuario\Desktop» → «~\Desktop», «/home/usuario/x» → «~/x». Windows
 * paths compare without case, Unix ones exactly. */
export function abbreviatePath(dir: string, home: string): string {
  const h = home.replace(/[\\/]+$/, "");
  if (!h) return dir;
  const fold = (x: string) => (isWindows() ? x.toLowerCase() : x);
  const lower = fold(dir);
  const hl = fold(h);
  if (lower === hl) return "~";
  if (lower.startsWith(hl) && (dir[h.length] === "\\" || dir[h.length] === "/")) return "~" + dir.slice(h.length);
  return dir;
}
