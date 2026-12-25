import { describe, expect, it } from "vitest";
import { normalizeTimeline, scopeOf } from "./timelineParams";

describe("normalizeTimeline", () => {
  it("keeps good values", () => {
    const all = { node: "abc234", person: "bcd345", place: "cde456", emotion: "def567", theme: "efg678" };
    expect(normalizeTimeline({ ...all, year: "2025" })).toEqual({ ...all, year: "2025" });
    for (const period of ["2025", "2025-12", "undated"]) expect(normalizeTimeline({ period })).toEqual({ period });
    expect(scopeOf({ ...all, year: "2025", after: "x" })).toEqual(all);
  });

  it("drops bad values", () => {
    expect(normalizeTimeline({ node: "abc", person: "ABC234", year: "25", period: "2025-13", extra: "1", theme: 4 })).toEqual({});
    expect(normalizeTimeline({ period: "2025-03-01" })).toEqual({});
  });

  it("lets the period win over the year and keeps a cursor only with a period", () => {
    expect(normalizeTimeline({ year: "2024", period: "2025-03", after: "a" })).toEqual({ period: "2025-03", after: "a" });
    expect(normalizeTimeline({ year: "2024", after: "a", before: "b" })).toEqual({ year: "2024" });
  });
});
