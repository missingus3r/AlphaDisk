// What the file lists do with files: show them in Explorer or Files (↵), open them (Ctrl+↵), mark them (space) and
// send them to the Recycle Bin (Supr). The backend opens and shows without admin rights and only ever
// recycles; this module asks first and tells what happened.
import * as api from "./api";
import { formatCount, formatSize } from "./format";
import { isWindows, joinPath, pathKey, sep } from "./platform";
import { t } from "./i18n";
import type { EntryRow, RecycleReport, TabId } from "./model";
import { currentRow, marks, moveSelection, toggleMark, unmark, type Item } from "./store";
import { askConfirm, showNotice, type Detail, type Section } from "./widgets/confirm";
import { toast } from "./widgets/toast";

/** How many items the confirmation names; the rest are counted. */
const NAMED = 5;

/** Full path of a row (`C:\` for a drive's root row, `/` or `/home` for a Unix volume's). */
export function rowPath(r: Pick<EntryRow, "dir" | "name">): string {
  if (r.dir) return joinPath(r.dir, r.name);
  return isWindows() ? `${r.name}\\` : r.name;
}

export const itemOf = (r: EntryRow): Item => ({ key: r.key, path: rowPath(r), name: r.name, alloc: r.alloc, volume: r.volume, cloud: r.cloud });

/** A path as the system compares it (Windows: no case, no trailing separator). */
const fold = pathKey;

/** Leaves out repeated paths and what is inside another item (the folder takes it along). */
export function dropNested(items: Item[]): Item[] {
  const keys = items.map((i) => fold(i.path));
  const all = new Set(keys);
  const seen = new Set<string>();
  return items.filter((_, i) => {
    const k = keys[i];
    if (seen.has(k)) return false;
    // Every folder above it: from `C:\a\b` up to `C:\a` (Windows), from `/a/b` up to `/a` (Unix).
    const s = sep();
    const min = isWindows() ? 2 : 1;
    for (let cut = k.lastIndexOf(s); cut >= min; cut = k.lastIndexOf(s, cut - 1)) if (all.has(k.slice(0, cut))) return false;
    seen.add(k);
    return true;
  });
}

/** The question before recycling: how many and how much. */
export function confirmMessage(n: number, bytes: number): string {
  const size = formatSize(bytes);
  return n === 1 ? t("¿Mandar 1 elemento ({size}) a la papelera?", { size }) : t("¿Mandar {n} elementos ({size}) a la papelera?", { n: formatCount(n), size });
}

const reason = (e: unknown) => t(String(e));

export async function reveal(item: Item): Promise<void> {
  try {
    await api.revealPath(item.path);
  } catch (e) {
    const text = isWindows() ? t("No se pudo mostrar «{name}» en el Explorador. {why}", { name: item.name, why: reason(e) }) : t("No se pudo mostrar «{name}» en Archivos. {why}", { name: item.name, why: reason(e) });
    toast(text, { kind: "error" });
  }
}

export async function openItem(item: Item): Promise<void> {
  try {
    await api.openPath(item.path);
  } catch (e) {
    toast(t("No se pudo abrir «{name}». {why}", { name: item.name, why: reason(e) }), { kind: "error" });
  }
}

/** The selected row of `tab`, when it is still a file (a deleted row says so). */
function selected(tab: TabId): Item | undefined {
  const r = currentRow[tab]?.();
  if (!r) return undefined;
  if (r.deleted) {
    toast(t("Ya no existe: se borró o se movió."), { kind: "error" });
    return undefined;
  }
  return itemOf(r);
}

/** ↵ in a file list. */
export function revealSelected(tab: TabId): void {
  const it = selected(tab);
  if (it) void reveal(it);
}

/** Ctrl+↵ in a file list. */
export function openSelected(tab: TabId): void {
  const it = selected(tab);
  if (it) void openItem(it);
}

/** Space: marks or unmarks the selected row and steps to the next one. */
export function markSelected(tab: TabId): void {
  const r = currentRow[tab]?.();
  if (!r || r.deleted) return;
  toggleMark(tab, itemOf(r));
  moveSelection(tab, 1);
}

/** The first few items by name and size, and how many more. */
function named(items: Item[]): Detail[] {
  const out: Detail[] = items.slice(0, NAMED).map((i) => ({ label: i.name, value: formatSize(i.alloc) }));
  if (items.length > NAMED) out.push({ label: t("y {n} más", { n: formatCount(items.length - NAMED) }) });
  return out;
}

/** After recycling: a short note when everything went, the list of what did not otherwise. */
async function tell(r: RecycleReport, sent: Item[]): Promise<void> {
  const byPath = new Map(sent.map((i) => [i.path, i]));
  const name = (p: string) => byPath.get(p)?.name || p;
  const went = r.recycled.length;
  if (!r.failed.length && !r.blocked.length && !r.deleted.length && !r.unconfirmed.length) {
    const bytes = r.recycled.reduce((a, p) => a + (byPath.get(p)?.alloc ?? 0), 0);
    const text = went === 1 ? t("«{name}» está en la papelera.", { name: name(r.recycled[0]) }) : t("{n} elementos en la papelera ({size}).", { n: formatCount(went), size: formatSize(bytes) });
    toast(text, { action: { label: t("Abrir la papelera"), run: () => void api.openRecycleBin().catch((e) => toast(reason(e), { kind: "error" })) } });
    return;
  }
  const total = formatCount(sent.length);
  const title =
    went === 0
      ? t("No se mandó nada a la papelera.")
      : went === 1
        ? t("1 de {total} elementos está en la papelera.", { total })
        : t("{n} de {total} elementos están en la papelera.", { n: formatCount(went), total });
  const sections: Section[] = [];
  const failed = [...r.failed, ...r.blocked];
  if (failed.length) sections.push({ title: t("No se pudieron mandar"), items: failed.map(([p, why]) => ({ label: name(p), note: t(why) })) });
  if (r.deleted.length) {
    const why = t("No entraba en la papelera y Windows preguntó antes de borrarlo.");
    sections.push({ title: t("Se borraron para siempre"), items: r.deleted.map((p) => ({ label: name(p), note: why })) });
  }
  if (r.unconfirmed.length) {
    const why = t("Windows no confirmó si fue a la papelera: fijate ahí antes de darlo por perdido.");
    sections.push({ title: t("Ya no están en su lugar"), items: r.unconfirmed.map((p) => ({ label: name(p), note: why })) });
  }
  await showNotice(title, sections);
}

/**
 * Sends `items` to the Recycle Bin: leaves out the protected ones (saying why), asks with the count and the
 * total size, recycles, and tells how it went. `null` when the user said no or the backend failed; else
 * what happened to each path, the protected ones in `blocked`.
 */
export async function recycleItems(items: Item[], opts: { note?: string } = {}): Promise<RecycleReport | null> {
  const list = dropNested(items);
  if (!list.length) return null;
  let blocked: [string, string][];
  try {
    blocked = await api.checkProtected(list.map((i) => i.path));
  } catch (e) {
    toast(t("No se pudo mandar a la papelera. {why}", { why: reason(e) }), { kind: "error" });
    return null;
  }
  const why = new Map(blocked);
  const rest = list.filter((i) => !why.has(i.path));
  const out: Detail[] = list.filter((i) => why.has(i.path)).map((i) => ({ label: i.name, note: t(why.get(i.path)!) }));
  if (!rest.length) {
    if (list.length === 1) toast(t("«{name}» no se puede mandar a la papelera. {why}", { name: list[0].name, why: out[0].note! }), { kind: "error" });
    else await showNotice(t("Nada de esto se puede mandar a la papelera."), [{ items: out }]);
    return { recycled: [], failed: [], blocked, deleted: [], unconfirmed: [] };
  }
  const bytes = rest.reduce((a, i) => a + i.alloc, 0);
  const sections: Section[] = [{ items: named(rest) }];
  // A cloud drive has no Recycle Bin: Windows will offer to delete for good after this question.
  const cloud = rest.filter((i) => i.cloud);
  if (cloud.length === 1) sections.push({ title: t("Sin papelera"), items: [{ label: cloud[0].name, note: t("Está en una unidad de la nube, que no tiene papelera: Windows va a preguntar antes de borrarlo para siempre.") }] });
  else if (cloud.length > 1)
    sections.push({
      title: t("Sin papelera"),
      items: [{ label: t("{n} elementos", { n: formatCount(cloud.length) }), note: t("Están en una unidad de la nube, que no tiene papelera: Windows va a preguntar antes de borrarlos para siempre.") }],
    });
  if (out.length) sections.push({ title: t("Quedan afuera"), items: out });
  const message = opts.note ? `${confirmMessage(rest.length, bytes)} ${opts.note}` : confirmMessage(rest.length, bytes);
  if (!(await askConfirm(message, t("Mandar a la papelera"), { sections }))) return null;
  let report: RecycleReport;
  try {
    report = await api.recycle(rest.map((i) => i.path));
  } catch (e) {
    toast(t("No se pudo mandar a la papelera. {why}", { why: reason(e) }), { kind: "error" });
    return null;
  }
  await tell(report, rest);
  return { ...report, blocked: [...blocked, ...report.blocked] };
}

/** What brings heavy folders back, for the question: each command once. */
export const regenerateNote = (hints: string[]): string => t("Se regeneran con: {cmds}", { cmds: [...new Set(hints)].join(" · ") });

/** Sends heavy folders (`name` should say which project they belong to) to the Recycle Bin, saying how they come back. */
export function recycleHeavy(items: Item[], hints: string[]): Promise<RecycleReport | null> {
  return recycleItems(items, { note: regenerateNote(hints) });
}

/** Supr: the marked rows of `tab`, or the selected one when nothing is marked. What is done (or can never go) is unmarked. */
export async function recycleFrom(tab: TabId): Promise<void> {
  const marked = [...marks(tab).values()];
  let items = marked;
  if (!items.length) {
    const it = selected(tab);
    if (!it) return;
    items = [it];
  }
  const report = await recycleItems(items);
  if (!report) return;
  const settled = new Set([...report.recycled, ...report.deleted, ...report.unconfirmed, ...report.blocked.map(([p]) => p)]);
  unmark(
    tab,
    marked.filter((m) => settled.has(m.path) && m.key !== undefined).map((m) => m.key!),
  );
}
