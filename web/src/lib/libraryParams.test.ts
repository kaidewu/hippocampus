import { describe, expect, it } from "vitest";
import { libraryApiQuery, normalizeCursor, normalizeLibrary } from "./libraryParams";

describe("normalizeLibrary", () => {
  it("defaults to entities and drops view and default sort", () => {
    expect(normalizeLibrary({})).toEqual({});
    expect(normalizeLibrary({ view: "entities", sort: "name" })).toEqual({});
    expect(normalizeLibrary({ view: "bogus" })).toEqual({});
  });

  it("keeps valid entity params", () => {
    expect(normalizeLibrary({ type: "Person", sort: "newest", after: "c1" })).toEqual({
      type: "Person", sort: "newest", after: "c1",
    });
  });

  it("drops keys of the other section", () => {
    expect(normalizeLibrary({ kind: "journal", author: "user", from: "2026-01-01" })).toEqual({});
    expect(normalizeLibrary({ view: "documents", type: "Person" })).toEqual({ view: "documents" });
    expect(normalizeLibrary({ view: "documents", sort: "name" })).toEqual({ view: "documents" });
  });

  it("drops bad type, kind, author and sort", () => {
    expect(normalizeLibrary({ type: "Foo", sort: "zzz" })).toEqual({});
    expect(normalizeLibrary({ view: "documents", kind: "x", author: "x", sort: "zzz" })).toEqual({ view: "documents" });
  });

  it("keeps document filters, validates and swaps dates", () => {
    expect(
      normalizeLibrary({ view: "documents", kind: "journal", author: "agent", from: "2026-05-02", to: "2026-05-01", sort: "oldest" }),
    ).toEqual({ view: "documents", kind: "journal", author: "agent", from: "2026-05-01", to: "2026-05-02", sort: "oldest" });
    expect(normalizeLibrary({ view: "documents", from: "2026-02-30", to: "nope" })).toEqual({ view: "documents" });
  });

  it("ignores non-string values", () => {
    expect(normalizeLibrary({ type: 5, after: 7 })).toEqual({});
  });
});

describe("cursors", () => {
  it("drops cursors over 1024 chars", () => {
    expect(normalizeCursor({ after: "a".repeat(1025) })).toEqual({});
    expect(normalizeCursor({ before: "a".repeat(1024) })).toEqual({ before: "a".repeat(1024) });
    expect(normalizeLibrary({ after: "a".repeat(1025) })).toEqual({});
  });

  it("drops both when after and before are present", () => {
    expect(normalizeCursor({ after: "a", before: "b" })).toEqual({});
    expect(normalizeLibrary({ view: "documents", after: "a", before: "b" })).toEqual({ view: "documents" });
  });
});

describe("libraryApiQuery", () => {
  it("drops view", () => {
    expect(libraryApiQuery({ view: "documents", kind: "journal", after: "c" })).toEqual({ kind: "journal", after: "c" });
  });
});
