import { createMemo, createSignal, For, onSettled, Show, untrack } from "solid-js";
import { t } from "../i18n";
import { setChangelogOpen } from "../store";
import { between, CHANGELOG, fmtDate } from "./changelog";
import { toast } from "./toast";

const UNRELEASED = "sin publicar";
const keyOf = (v: string | null) => v ?? UNRELEASED;

/** «Novedades»: each version with its commits (in Spanish, as written); can be filtered "from one version to another". */
export function ChangelogModal(props: { current?: string }) {
  const close = () => setChangelogOpen(false);
  const versions = CHANGELOG.filter((v) => v.version).map((v) => v.version!);
  const [from, setFrom] = createSignal("");
  const [to, setTo] = createSignal("");
  const shown = createMemo(() => between(CHANGELOG, from() || undefined, to() || undefined));
  // Open by default: the running version (or the first in the list).
  const first = untrack(() => props.current);
  const [open, setOpen] = createSignal<Set<string>>(new Set([first && versions.includes(first) ? first : keyOf(CHANGELOG[0]?.version ?? null)]));
  const toggle = (k: string) => {
    const s = new Set(open());
    if (s.has(k)) s.delete(k);
    else s.add(k);
    setOpen(s);
  };
  const [body, setBody] = createSignal<string | null>(null);
  const total = () => shown().reduce((n, v) => n + v.commits.length, 0);
  const summary = () => {
    const n = total();
    const v = shown().length;
    if (v !== 1) return t("{n} commits en {v} versiones", { n, v });
    return n === 1 ? t("1 commit en 1 versión") : t("{n} commits en 1 versión", { n });
  };
  const commits = (n: number) => (n === 1 ? t("1 commit") : t("{n} commits", { n }));
  const copy = (hash: string) => {
    const write = navigator.clipboard?.writeText(hash);
    if (!write) return toast(t("No se pudo copiar"), { kind: "error" });
    return write
      .then(() => toast(t("Copiado: {hash}", { hash: hash.slice(0, 7) })))
      .catch(() => toast(t("No se pudo copiar"), { kind: "error" }));
  };

  let closeBtn!: HTMLButtonElement;
  onSettled(() => {
    queueMicrotask(() => closeBtn?.focus());
  });

  return (
    <div class="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div class="changelog" role="dialog" aria-modal="true" aria-label={t("Novedades de AlphaDisk")}>
        <header class="chg-head">
          <h2>{t("Novedades")}</h2>
          <span class="chg-summary">{summary()}</span>
          <button ref={closeBtn} type="button" class="chg-close" title={t("Cerrar (Esc)")} onClick={close}>
            ×
          </button>
        </header>
        <div class="chg-range">
          <label>
            {t("Después de")}
            <select value={from()} onChange={(e) => setFrom(e.currentTarget.value)}>
              <option value="">{t("el principio")}</option>
              <For each={versions}>{(v) => <option value={v}>{v}</option>}</For>
            </select>
          </label>
          <label>
            {t("hasta")}
            <select value={to()} onChange={(e) => setTo(e.currentTarget.value)}>
              <option value="">{t("lo último")}</option>
              <For each={versions}>{(v) => <option value={v}>{v}</option>}</For>
            </select>
          </label>
          <button type="button" class="chg-link" onClick={() => setOpen(new Set(shown().map((v) => keyOf(v.version))))}>
            {t("abrir todas")}
          </button>
          <button type="button" class="chg-link" onClick={() => setOpen(new Set<string>())}>
            {t("cerrar todas")}
          </button>
        </div>
        <div class="chg-list">
          <For each={shown()} fallback={<p class="chg-empty">{t("No hay versiones en ese rango.")}</p>}>
            {(v) => {
              const k = keyOf(v.version);
              return (
                <section class={["chg-version", { current: v.version === props.current }]}>
                  <button type="button" class="chg-vhead" onClick={() => toggle(k)}>
                    <span class="chg-caret">{open().has(k) ? "▾" : "▸"}</span>
                    <b>{v.version ? `v${v.version}` : t("Sin publicar")}</b>
                    <Show when={v.version === props.current}>
                      <span class="chg-badge">{t("la que usás")}</span>
                    </Show>
                    <span class="chg-meta">
                      {[fmtDate(v.date), commits(v.commits.length)].filter(Boolean).join(" · ")}
                    </span>
                  </button>
                  <Show when={open().has(k)}>
                    <ul class="chg-commits">
                      <For each={v.commits}>
                        {(c) => (
                          <li>
                            <div class={["chg-commit", { expandable: !!c.body }]} onClick={() => c.body && setBody(body() === c.hash ? null : c.hash)}>
                              <code
                                class="chg-hash"
                                title={`${c.hash}\n${t("Clic: copiar")}`}
                                onClick={(e) => {
                                  e.stopPropagation();
                                  void copy(c.hash);
                                }}
                              >
                                {c.short}
                              </code>
                              <span class="chg-subject">{c.subject}</span>
                              <span class="chg-date">{fmtDate(c.date)}</span>
                              <Show when={c.body}>
                                <span class="chg-more">{body() === c.hash ? "▾" : "…"}</span>
                              </Show>
                            </div>
                            <Show when={body() === c.hash}>
                              <pre class="chg-body">{c.body}</pre>
                            </Show>
                          </li>
                        )}
                      </For>
                    </ul>
                  </Show>
                </section>
              );
            }}
          </For>
        </div>
      </div>
    </div>
  );
}
