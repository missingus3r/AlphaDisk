import { createSignal } from "solid-js";
import { t } from "../i18n";

/** One line under the question: a name, and its size (`value`) or why (`note`). Text already translated. */
export interface Detail {
  label: string;
  value?: string;
  note?: string;
}

/** A group of lines, with an optional title («Quedan afuera»). */
export interface Section {
  title?: string;
  items: Detail[];
}

/**
 * In-app confirmation. `window.confirm` doesn't work in AlphaDisk: the Tauri
 * dialog plugin replaces it with an async function (it returns a promise, which always
 * counts as "yes") and the app also lacks the permission to show that dialog.
 */
export interface PendingConfirm {
  message: string;
  ok: string;
  /** Lines under the message (what will be affected, what stays out). */
  sections?: Section[];
  /** Only the `ok` button: a notice to read, not a question. */
  single?: boolean;
  resolve: (yes: boolean) => void;
}

export interface ConfirmOptions {
  sections?: Section[];
  single?: boolean;
}

const [pending, setPending] = createSignal<PendingConfirm | null>(null);
export const pendingConfirm = pending;

/** Asks and waits. A new question cancels (with "no") any that was open. */
export function askConfirm(message: string, ok = t("Aceptar"), opts: ConfirmOptions = {}): Promise<boolean> {
  pending()?.resolve(false);
  return new Promise((resolve) => setPending({ message, ok, sections: opts.sections, single: opts.single, resolve }));
}

/** A notice with lines to read and one button; resolves when it is closed. */
export function showNotice(message: string, sections: Section[]): Promise<void> {
  return askConfirm(message, t("Entendido"), { sections, single: true }).then(() => undefined);
}

export function answerConfirm(yes: boolean): void {
  const p = pending();
  if (!p) return;
  setPending(null);
  p.resolve(yes);
}
