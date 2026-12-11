import { createEffect, untrack } from "solid-js";

/**
 * Runs `fn` each time `deps` re-runs, like Solid 1's `createEffect(on(deps, fn))`: only what `deps` reads is
 * tracked. `fn` is imperative work (loads, refreshes, keeping the selection in view, drawing) and what it reads
 * is the current state at that moment, on purpose: those reads are not dependencies.
 */
export function onChange<T>(deps: () => T, fn: (value: T) => void, opts?: { defer?: boolean }): void {
  // Nothing is handed back: an apply half that returns anything but a cleanup function halts all of Solid.
  createEffect(
    deps,
    (value) => {
      untrack(() => fn(value));
    },
    opts,
  );
}
