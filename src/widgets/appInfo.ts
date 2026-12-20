/** Version of the running build (a single query per window): `app_info` of src-tauri/src/commands.rs. */
import { invoke } from "@tauri-apps/api/core";
import { locale, t } from "../i18n";

export interface AppInfo {
  version: string;
  /** Short commit; with "+" if there were uncommitted changes at build time ("" without git). */
  commit: string;
  /** Unix (seconds). */
  built: number;
  exe: string;
}

let cached: Promise<AppInfo | null> | null = null;
/** `null` when there is no backend (demo.html, vite alone). */
export const appInfo = () => (cached ??= invoke<AppInfo>("app_info").catch(() => null));

/** "AlphaDisk 0.2.4 · commit 4e61b80 (con cambios sin commitear) · compilado 20/12/2026 10:35 · ruta del exe", one per line. */
export function versionTooltip(i: AppInfo): string {
  const built = i.built ? new Date(i.built * 1000).toLocaleString(locale(), { dateStyle: "short", timeStyle: "short" }) : "?";
  const dirty = i.commit.endsWith("+");
  const hash = i.commit.replace(/\+$/, "");
  const commit = hash ? (dirty ? t("commit {hash} (con cambios sin commitear)", { hash }) : t("commit {hash}", { hash })) : t("sin datos de git");
  return [`AlphaDisk ${i.version}`, commit, t("compilado {date}", { date: built }), i.exe].filter(Boolean).join("\n");
}
