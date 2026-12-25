import { describe, expect, it } from "vitest";
import { normalizeSearch, parseSearch, stringifySearch } from "./searchParams";

describe("search serializers", () => {
  it("round trips plain strings", () => {
    for (const q of ["2024", "true", "null", "ñ", "a&b=c", '{"a":1}']) {
      const text = stringifySearch({ q });
      expect(parseSearch(text)).toEqual({ q });
    }
    expect(stringifySearch({ q: "2024" })).toBe("?q=2024");
  });

  it("orders keys and omits empty values", () => {
    expect(stringifySearch({ client: "c", q: "x", type: "Place", lang: "" })).toBe("?q=x&type=Place&client=c");
    expect(stringifySearch({})).toBe("");
  });

  it("keeps the login next param", () => {
    expect(parseSearch("?next=%2Flibrary")).toEqual({ next: "/library" });
    expect(stringifySearch({ next: "/library" })).toBe("?next=%2Flibrary");
  });
});

describe("normalizeSearch", () => {
  it("drops invalid values", () => {
    const out = normalizeSearch({
      q: "x", type: "Foo", author: "x", from: "2026-13-01", lang: "eng", client: "bad\u0007c",
    });
    expect(out).toEqual({ q: "x" });
  });

  it("keeps valid values and trims q", () => {
    const out = normalizeSearch({
      q: "  pottery ", type: "Person", author: "agent", from: "2026-01-01", to: "2026-02-01", lang: "und", client: "my client",
    });
    expect(out).toEqual({
      q: "pottery", type: "Person", author: "agent", from: "2026-01-01", to: "2026-02-01", lang: "und", client: "my client",
    });
  });

  it("handles empty, non-string and long q", () => {
    expect(normalizeSearch({})).toEqual({ q: "" });
    expect(normalizeSearch({ q: 2024 })).toEqual({ q: "" });
    expect(normalizeSearch({ q: "a".repeat(1200) }).q).toHaveLength(1000);
  });

  it("swaps reversed dates and rejects impossible days", () => {
    expect(normalizeSearch({ q: "x", from: "2026-05-02", to: "2026-05-01" })).toEqual({
      q: "x", from: "2026-05-01", to: "2026-05-02",
    });
    expect(normalizeSearch({ q: "x", from: "2026-02-30" })).toEqual({ q: "x" });
  });

  it("keeps only years from 1900 to 2100", () => {
    expect(normalizeSearch({ q: "x", from: "1899-12-31", to: "2101-01-01" })).toEqual({ q: "x" });
    expect(normalizeSearch({ q: "x", from: "1900-01-01", to: "2100-12-31" })).toEqual({
      q: "x", from: "1900-01-01", to: "2100-12-31",
    });
  });
});

describe("library keys", () => {
  it("appends library keys after the search keys in KEYS order", () => {
    expect(
      stringifySearch({ before: "b", sort: "oldest", kind: "journal", view: "documents", client: "c", q: "x", type: "Place" }),
    ).toBe("?q=x&type=Place&client=c&view=documents&kind=journal&sort=oldest&before=b");
  });
});
