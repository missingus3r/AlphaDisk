import { flush } from "solid-js";
import { describe, expect, it } from "vitest";
import { setLang } from "../i18n";
import { versionTooltip } from "./appInfo";
import { between, CHANGELOG, cmpVersion, fmtDate, type ChangeVersion } from "./changelog";

const v = (version: string | null): ChangeVersion => ({ version, date: null, released: version !== null, commits: [] });
const list = [v(null), v("0.10.0"), v("0.3.0"), v("0.2.0"), v("0.1.0")];
const names = (l: ChangeVersion[]) => l.map((x) => x.version ?? "sin publicar");

describe("changelog entre versiones", () => {
  it("compara números, no texto", () => {
    expect(cmpVersion("0.10.0", "0.9.9")).toBeGreaterThan(0);
    expect(cmpVersion("1.0.0", "1.0.0")).toBe(0);
    expect(cmpVersion("0.2.1", "0.2.4")).toBeLessThan(0);
  });

  it("lo que cambió después de una versión hasta otra", () => {
    expect(names(between(list, "0.1.0", "0.3.0"))).toEqual(["0.3.0", "0.2.0"]);
    expect(names(between(list, "0.2.0"))).toEqual(["sin publicar", "0.10.0", "0.3.0"]);
    expect(names(between(list, undefined, "0.2.0"))).toEqual(["0.2.0", "0.1.0"]);
    expect(names(between(list))).toHaveLength(5);
  });

  it("el changelog generado tiene las versiones de los tags, de la más nueva a la más vieja", () => {
    const tagged = CHANGELOG.filter((x) => x.version !== null).map((x) => x.version!);
    expect(tagged.length).toBeGreaterThan(0);
    expect([...tagged].sort((a, b) => cmpVersion(b, a))).toEqual(tagged);
  });

  it("fechas con el formato del idioma", () => {
    const iso = "2026-11-23T12:00:00Z";
    expect(fmtDate(iso)).toBe("23/11/2026");
    setLang("en");
    flush();
    expect(fmtDate(iso)).toBe("11/23/2026");
    setLang("es");
    flush();
    expect(fmtDate(null)).toBe("");
  });
});

describe("tooltip de la versión", () => {
  const info = { version: "0.2.4", commit: "4e61b80", built: 0, exe: "/opt/alphadisk/alphadisk" };

  it("versión, commit, fecha y ruta del exe", () => {
    expect(versionTooltip(info)).toBe("AlphaDisk 0.2.4\ncommit 4e61b80\ncompilado ?\n/opt/alphadisk/alphadisk");
  });

  it("marca los cambios sin commitear y la falta de git", () => {
    expect(versionTooltip({ ...info, commit: "4e61b80+" })).toContain("commit 4e61b80 (con cambios sin commitear)");
    expect(versionTooltip({ ...info, commit: "" })).toContain("sin datos de git");
    expect(versionTooltip({ ...info, built: 1_766_000_000 })).not.toContain("compilado ?");
  });
});
