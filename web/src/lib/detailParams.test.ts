import { describe, expect, it } from "vitest";
import { normalizeDocSearch } from "./detailParams";

describe("normalizeDocSearch", () => {
  it("keeps view=alternate", () => {
    expect(normalizeDocSearch({ view: "alternate" })).toEqual({ view: "alternate" });
  });

  it("drops other values and unknown keys", () => {
    expect(normalizeDocSearch({ view: "bogus", x: "1" })).toEqual({});
    expect(normalizeDocSearch({ view: ["alternate"] })).toEqual({});
    expect(normalizeDocSearch({})).toEqual({});
  });
});
