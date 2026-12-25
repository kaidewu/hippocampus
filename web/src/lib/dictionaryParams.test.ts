import { describe, expect, it } from "vitest";
import { normalizeDictionary } from "./dictionaryParams";

const cursor = "1.0190f3a2000070008000000000000001.alder";

describe("normalizeDictionary", () => {
  it("keeps a trimmed lookup, a bare entry key and a cursor", () => {
    expect(normalizeDictionary({ q: "  Vessaday ", entry: "ab12", after: cursor, extra: "x" })).toEqual({ q: "Vessaday", entry: "ab12", after: cursor });
    expect(normalizeDictionary({ q: "123", entry: "1e10" })).toEqual({ q: "123", entry: "1e10" });
  });

  it("cuts a long lookup by code point", () => {
    expect([...normalizeDictionary({ q: "𝔞".repeat(201) }).q!]).toHaveLength(200);
  });

  it("drops what the server would reject", () => {
    for (const q of ["", "   ", "\u0301", " \u0301 \u0308 ", "a\u0000b", "a\tb", 5]) expect(normalizeDictionary({ q })).toEqual({});
    for (const entry of ["n:ab12", "a".repeat(33), "", "a b"]) expect(normalizeDictionary({ entry })).toEqual({});
    expect(normalizeDictionary({ after: cursor, before: cursor })).toEqual({});
  });
});
