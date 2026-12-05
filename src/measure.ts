// scripts/measure-gpui.mjs only: with `--measure-queries <file>`, once the script creates the file (when the rest
// phase ends) and a disk is indexed, its queries are typed into Buscar one every 2 s, then the box is emptied.
// Without the argument the first call says so and nothing else happens. gpui-app/ does the same (src/measure.rs).
import * as api from "./api";
import { setFilter, statuses } from "./store";

const POLL_MS = 500;
const EVERY_MS = 2000;
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

export async function runMeasureQueries(): Promise<void> {
  for (;;) {
    const queries = await api.measureQueries().catch(() => null);
    if (queries === null) return;
    const ready = Object.values(statuses()).some((s) => s.phase === "ready");
    if (ready && queries.length > 0) {
      for (const q of [...queries, ""]) {
        setFilter("search", q);
        if (q) await api.measureTyped(q).catch(() => {});
        await sleep(EVERY_MS);
      }
      return;
    }
    await sleep(POLL_MS);
  }
}
