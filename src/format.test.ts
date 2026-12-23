import { expect, test } from "vitest";
import { bytes, percent } from "./format";

const MB = 1024 * 1024;

test("bytes", () => {
  expect(bytes(0)).toBe("0 MB");
  expect(bytes(349.4 * MB)).toBe("349 MB");
  expect(bytes(999.4 * MB)).toBe("999 MB");
  expect(bytes(999.6 * MB)).toBe("1.0 GB");
  expect(bytes(1450 * MB)).toBe("1.4 GB");
  expect(bytes(90 * 1024 * MB)).toBe("90.0 GB");
});

test("percent", () => {
  expect([0, 0.04, 2, 9.94, 9.96, 13.4, 100].map(percent)).toEqual([
    "0 %",
    "0.0 %",
    "2.0 %",
    "9.9 %",
    "10 %",
    "13 %",
    "100 %",
  ]);
});
