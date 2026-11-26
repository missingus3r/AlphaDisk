import { expect, test } from "vitest";
import { t } from "./index";

test("t fills {variables}", () => {
  expect(t("Cerrar {n} pestañas", { n: 3 })).toBe("Cerrar 3 pestañas");
});
