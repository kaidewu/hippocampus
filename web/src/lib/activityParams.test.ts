import { describe, expect, it } from "vitest";
import { activityApiQuery, normalizeActivity } from "./activityParams";

describe("normalizeActivity", () => {
  it("keeps valid values and drops unknown keys", () => {
    expect(normalizeActivity({ entity: "node", op: "create", device: "laptop", client: "zq-canary-client", x: "1" })).toEqual({
      entity: "node", op: "create", device: "laptop", client: "zq-canary-client",
    });
  });

  it("drops values outside closed sets", () => {
    expect(normalizeActivity({ entity: "bogus", op: "nope" })).toEqual({});
  });

  it("swaps reversed dates and drops invalid ones", () => {
    expect(normalizeActivity({ from: "2026-03-05", to: "2026-03-01" })).toEqual({ from: "2026-03-01", to: "2026-03-05" });
    expect(normalizeActivity({ from: "2026-02-30", to: "2026-03-01" })).toEqual({ to: "2026-03-01" });
  });

  it("drops facets over 64 characters or with control characters", () => {
    expect(normalizeActivity({ device: "d".repeat(65), client: "a\nb" })).toEqual({});
    expect(normalizeActivity({ device: "d".repeat(64) })).toEqual({ device: "d".repeat(64) });
  });
});

describe("activityApiQuery", () => {
  it("returns strings only", () => {
    const q = activityApiQuery({ from: "2026-03-02", to: "2026-03-02", op: "set", device: "desk" });
    for (const v of Object.values(q)) expect(typeof v).toBe("string");
    expect(q.from).toBe(String(new Date(2026, 2, 2).getTime()));
    expect(q).toMatchObject({ op: "set", device: "desk" });
  });

  it("makes to the next local midnight, so one day spans at least 23 hours", () => {
    const q = activityApiQuery({ from: "2026-03-08", to: "2026-03-08" });
    expect(q.to).toBe(String(new Date(2026, 2, 9).getTime()));
    expect(Number(q.to) - Number(q.from)).toBeGreaterThanOrEqual(23 * 3_600_000);
  });

  it("is empty without filters", () => {
    expect(activityApiQuery({})).toEqual({});
  });
});
