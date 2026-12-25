import { describe, expect, it } from "vitest";
import { normalizeGraph } from "./graphParams";
import { stringifySearch } from "./searchParams";

describe("normalizeGraph", () => {
  it("orders hide canonically and drops Self, unknown and duplicate types", () => {
    expect(normalizeGraph({ hide: "Term,Theme,Self,Nope,Term,," })).toEqual({ hide: "Theme,Term" });
  });

  it("omits empty hide and keeps self only as show", () => {
    expect(normalizeGraph({ hide: "Self,x" })).toEqual({});
    expect(normalizeGraph({ self: "show" })).toEqual({ self: "show" });
    expect(normalizeGraph({ self: "hide" })).toEqual({});
    expect(normalizeGraph({ self: true, hide: 3 })).toEqual({});
  });

  it("keeps unlinked only as hide, after self", () => {
    expect(normalizeGraph({ unlinked: "show" })).toEqual({});
    expect(stringifySearch({ ...normalizeGraph({ unlinked: "hide", self: "show" }) })).toBe("?self=show&unlinked=hide");
  });

  it("drops unknown keys", () => {
    expect(normalizeGraph({ q: "x", after: "c", self: "show" })).toEqual({ self: "show" });
  });

  it("stringifies hide before self in stable order", () => {
    expect(stringifySearch({ self: "show", hide: "Theme" })).toBe("?hide=Theme&self=show");
  });
});
