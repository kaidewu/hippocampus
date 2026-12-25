import { afterEach, describe, expect, it, vi } from "vitest";
import { TRAIL_MAX, extendTrail, readTrail, resolveTrail, rotateTrailEpoch, trailEpoch, type TrailStep } from "./trail";

const alder: TrailStep = { handle: "n:abc123", name: "Alder" };
const bea: TrailStep = { handle: "n:bea777", name: "Bea" };
const ced: TrailStep = { handle: "n:ced888", name: "Ced" };
const dov: TrailStep = { handle: "n:dav999", name: "Dov" };

const many = Array.from({ length: TRAIL_MAX + 2 }, (_, i) => ({ handle: `n:aaaa${10 + i}`, name: `Step ${i}` }));

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("extendTrail", () => {
  it("appends a new step", () => {
    expect(extendTrail([alder], bea)).toEqual([alder, bea]);
  });

  it("shortens on revisit and takes the new name", () => {
    const renamed = { ...alder, name: "Alder II" };
    expect(extendTrail([alder, bea, ced], renamed)).toEqual([renamed]);
  });

  it("keeps the last steps up to the cap", () => {
    const steps = many.reduce<TrailStep[]>(extendTrail, []);
    expect(steps).toEqual(many.slice(-TRAIL_MAX));
  });
});

describe("readTrail", () => {
  const read = (steps: unknown) => readTrail({ epoch: "e1", steps }, "e1");

  it("returns valid steps without extra fields", () => {
    expect(read([{ ...alder, extra: 1 }, bea])).toEqual([alder, bea]);
  });

  it.each([
    ["another epoch", { epoch: "e0", steps: [alder] }],
    ["null", null],
    ["a string", "trail"],
    ["non-array steps", { epoch: "e1", steps: { 0: alder } }],
  ])("rejects %s", (_, value) => {
    expect(readTrail(value, "e1")).toEqual([]);
  });

  it.each([
    ["null", null],
    ["a short handle", { handle: "n:abc12", name: "Ced" }],
    ["a long handle", { handle: `n:${"a".repeat(17)}`, name: "Ced" }],
    ["a letter outside the alphabet", { handle: "n:abcil0", name: "Ced" }],
    ["a document handle", { handle: "d:abc123", name: "Ced" }],
    ["a blank name", { handle: "n:ced888", name: "  " }],
    ["a long name", { handle: "n:ced888", name: "a".repeat(201) }],
    ["a missing name", { handle: "n:ced888" }],
  ])("drops %s", (_, bad) => {
    expect(read([alder, bad, bea])).toEqual([alder, bea]);
  });

  it("counts the name limit in code points", () => {
    const step = { handle: "n:ced888", name: "\u{1F332}".repeat(200) };
    expect(read([step])).toEqual([step]);
  });

  it("keeps the last valid steps up to the cap", () => {
    expect(read([...many, null])).toEqual(many.slice(-TRAIL_MAX));
  });
});

describe("resolveTrail", () => {
  const unknown = () => undefined;

  it("keeps unknown steps and adds the current one", () => {
    expect(resolveTrail([alder, bea], ced, unknown)).toEqual([alder, bea, ced]);
  });

  it("drops forgotten steps", () => {
    const fresh = (h: string) => (h === alder.handle ? null : undefined);
    expect(resolveTrail([alder, bea], ced, fresh)).toEqual([bea, ced]);
  });

  it("applies a cached rename", () => {
    const renamed = { ...alder, name: "Alder II" };
    const fresh = (h: string) => (h === alder.handle ? renamed : undefined);
    expect(resolveTrail([alder], bea, fresh)).toEqual([renamed, bea]);
  });

  it("collapses two steps that now resolve to one record", () => {
    const fresh = (h: string) => (h === ced.handle ? alder : undefined);
    expect(resolveTrail([alder, bea, ced], dov, fresh)).toEqual([alder, dov]);
  });

  it("shortens when the current record is already in the trail", () => {
    expect(resolveTrail([alder, bea, ced], bea, unknown)).toEqual([alder, bea]);
  });
});

describe("trail epoch", () => {
  const deny = () => {
    throw new Error("denied");
  };

  it("is stable until rotated", () => {
    const first = trailEpoch();
    expect(trailEpoch()).toBe(first);
    rotateTrailEpoch();
    expect(trailEpoch()).not.toBe(first);
  });

  it.each([
    ["all of storage throws", ["getItem", "setItem"]],
    ["only writes throw", ["setItem"]],
    ["only reads throw", ["getItem"]],
  ] as const)("stays stable and rotates when %s", (_, methods) => {
    const before = trailEpoch();
    for (const method of methods) vi.spyOn(Storage.prototype, method).mockImplementation(deny);
    rotateTrailEpoch();
    const next = trailEpoch();
    expect(next).not.toBe(before);
    expect(trailEpoch()).toBe(next);
  });

  it("needs no crypto.randomUUID", () => {
    vi.stubGlobal("crypto", {});
    const before = trailEpoch();
    rotateTrailEpoch();
    expect(trailEpoch()).not.toBe(before);
  });
});
