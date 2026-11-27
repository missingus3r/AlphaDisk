/**
 * The system AlphaDisk runs on, and what changes with it: the path separator, how paths compare, and the
 * names of the system's own things (Explorer or Files). It is known synchronously from the WebView's user agent
 * (WebView2 says "Windows"; WebKitGTK, "X11; Linux"), so it can be used anywhere.
 *
 * Tests run in Node (user agent "Node.js/…"): they count as Windows, like the app was born, unless they call
 * `setOs("linux")`.
 */
import { k } from "./i18n";

export type Os = "windows" | "linux";

function detect(): Os {
  const ua = typeof navigator !== "undefined" ? navigator.userAgent || "" : "";
  return /Linux|X11/.test(ua) && !/Windows/.test(ua) ? "linux" : "windows";
}

let os: Os = detect();

export const currentOs = (): Os => os;
export const isWindows = (): boolean => os === "windows";

/** Only for tests: pretend to be on the other system. */
export function setOs(o: Os): void {
  os = o;
}

/** The separator of the system's paths. */
export const sep = (): "\\" | "/" => (os === "windows" ? "\\" : "/");

/** A folder and a name inside it: `C:\a` + `b`, `/home` + `b`, and `/` + `b` is `/b`. */
export function joinPath(dir: string, name: string): string {
  const s = sep();
  return dir.endsWith(s) ? `${dir}${name}` : `${dir}${s}${name}`;
}

/** The parts of a path (`C:\a\b` → `C:`, `a`, `b`; `/a/b` → `a`, `b`). */
export const splitPath = (p: string): string[] => p.split(sep()).filter(Boolean);

/** A path as the system compares it: Windows without case and without a trailing separator; Unix exactly. */
export function pathKey(p: string): string {
  if (os === "windows") return p.replace(/[\\/]+$/, "").toUpperCase();
  return p.length > 1 ? p.replace(/\/+$/, "") : p;
}

/** The file manager, for the messages: «el Explorador» / «Archivos». */
export const fileManager = (): string => (os === "windows" ? k("el Explorador") : k("Archivos"));
