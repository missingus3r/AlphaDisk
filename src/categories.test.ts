import { expect, test } from "vitest";
import { CATEGORIES, hasTipo, toggleTipo } from "./categories";

test("ten categories in model.rs order", () => {
  expect(CATEGORIES.map((c) => c.id)).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
});

test("toggleTipo adds the category and a second click takes it out", () => {
  expect(toggleTipo("", 0)).toBe("tipo:video");
  expect(toggleTipo("foto  ", 1)).toBe("foto tipo:imagenes");
  expect(toggleTipo("foto tipo:imagenes >1mb", 1)).toBe("foto >1mb");
});

test("hasTipo finds the category token, any case", () => {
  expect(hasTipo("foto TIPO:Imagenes", 1)).toBe(true);
  expect(hasTipo("foto tipo:imagenesx", 1)).toBe(false);
});
