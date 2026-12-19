import { describe, expect, it } from "vitest";
import { safeNext } from "./safeNext";

describe("safeNext", () => {
  it("keeps a same-origin path with query", () => {
    expect(safeNext("/library?t=x")).toBe("/library?t=x");
  });
  it.each(["//evil.test", "/\\evil", "https://evil.test", "", null, undefined, 5])(
    "falls back to /search for %j",
    (value) => {
      expect(safeNext(value)).toBe("/search");
    },
  );
});
