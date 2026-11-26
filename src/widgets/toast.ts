import { createSignal } from "solid-js";

/** A short message at the bottom of the window (text already translated), with an optional action. */
export interface Toast {
  text: string;
  kind: "ok" | "error";
  action?: { label: string; run: () => void };
}

const [current, setCurrent] = createSignal<Toast | null>(null);
export const currentToast = current;

let timer: ReturnType<typeof setTimeout> | undefined;

/** Shows `text` for a few seconds (longer with an action); a new one replaces the one shown. */
export function toast(text: string, opts: { kind?: Toast["kind"]; action?: Toast["action"] } = {}): void {
  clearTimeout(timer);
  setCurrent({ text, kind: opts.kind ?? "ok", action: opts.action });
  timer = setTimeout(dismissToast, opts.action ? 7000 : 4500);
}

export function dismissToast(): void {
  clearTimeout(timer);
  timer = undefined;
  setCurrent(null);
}
