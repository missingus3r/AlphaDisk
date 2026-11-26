import { describe, expect, test } from "vitest";
import { abbreviatePath, formatCount, formatRelative, formatSize } from "./format";

describe("formatSize", () => {
  test("bytes, one decimal below 100 and none from 100", () => {
    expect(formatSize(0)).toBe("0 B");
    expect(formatSize(512)).toBe("512 B");
    expect(formatSize(1536)).toBe("1,5 KB");
    expect(formatSize(58626355200)).toBe("54,6 GB");
    expect(formatSize(255550554112)).toBe("238 GB");
  });

  test("whole values drop the decimal and units never show 1024", () => {
    expect(formatSize(1024)).toBe("1 KB");
    expect(formatSize(1024 * 1024 - 1)).toBe("1 MB");
    expect(formatSize(2 * 1024 ** 4)).toBe("2 TB");
  });
});

test("formatCount groups thousands with dots", () => {
  expect(formatCount(896109)).toBe("896.109");
  expect(formatCount(1234)).toBe("1.234");
  expect(formatCount(999)).toBe("999");
  expect(formatCount(1500000)).toBe("1.500.000");
});

describe("formatRelative", () => {
  const DAY = 86400;
  // 2026-11-25 15:00 local time, in unix seconds.
  const now = Math.floor(new Date(2026, 10, 25, 15, 0, 0).getTime() / 1000);

  test("today and yesterday", () => {
    expect(formatRelative(now - 60, now)).toBe("hoy");
    expect(formatRelative(now + 3600, now)).toBe("hoy");
    expect(formatRelative(now - DAY, now)).toBe("ayer"); // exactly one day
  });

  test("days, weeks, months and years", () => {
    expect(formatRelative(now - 2 * DAY, now)).toBe("hace 2 días");
    expect(formatRelative(now - 6 * DAY, now)).toBe("hace 6 días");
    expect(formatRelative(now - 7 * DAY, now)).toBe("hace 1 semana"); // exactly seven days
    expect(formatRelative(now - 21 * DAY, now)).toBe("hace 3 semanas");
    expect(formatRelative(now - 31 * DAY, now)).toBe("hace 1 mes");
    expect(formatRelative(now - 155 * DAY, now)).toBe("hace 5 meses");
    expect(formatRelative(now - 366 * DAY, now)).toBe("hace 1 año");
    expect(formatRelative(now - 3 * 366 * DAY, now)).toBe("hace 3 años");
  });
});

describe("abbreviatePath", () => {
  const home = "C:\\Users\\usuario";

  test("replaces the user folder with ~", () => {
    expect(abbreviatePath("C:\\Users\\usuario\\Desktop", home)).toBe("~\\Desktop");
    expect(abbreviatePath("C:\\Users\\usuario", home)).toBe("~");
    expect(abbreviatePath("c:\\users\\USUARIO\\Desktop", home + "\\")).toBe("~\\Desktop");
  });

  test("leaves other paths alone", () => {
    expect(abbreviatePath("C:\\Users\\usuario2\\Desktop", home)).toBe("C:\\Users\\usuario2\\Desktop");
    expect(abbreviatePath("D:\\Fotos", home)).toBe("D:\\Fotos");
    expect(abbreviatePath("C:\\Users\\usuario\\Desktop", "")).toBe("C:\\Users\\usuario\\Desktop");
  });
});
