import { expect, test } from "vitest";
import { SEARCH_SORTS } from "./model";

test("Buscar offers every order of the spec, match quality first", () => {
  // Spec 5.4: match quality by default; name, size, date or folder on request.
  expect(SEARCH_SORTS.map((s) => s.key)).toEqual(["match", "name", "size", "date", "path"]);
  expect(SEARCH_SORTS.map((s) => s.label)).toEqual(["coincidencia", "nombre", "tamaño", "fecha", "carpeta"]);
});
