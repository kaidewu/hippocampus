import { describe, expect, it } from "vitest";
import type { CardEdge } from "../types/api";
import { duplicateNames, linkSummary, type Segment } from "./articleLinks";

const edge = (name: string, handle: string, over: Partial<CardEdge> = {}): CardEdge => ({
  dir: "out", edge_type: "friend_of", other_handle: handle, other_name: name, other_type: "Person", note: null, ...over,
});

const joined = (segments: Segment[]): string => segments.map((s) => (typeof s === "string" ? s : s.text)).join("");
const linked = (segments: Segment[]): string[] => segments.flatMap((s) => (typeof s === "string" ? [] : [s.text]));

describe("linkSummary", () => {
  it("links a neighbor once and preserves the surrounding text", () => {
    const input = "Alder met Bea at the kiln.";
    const out = linkSummary(input, [edge("Bea", "n:7kq2m9")], ["Alder"]);
    expect(out).toEqual(["Alder met ", { text: "Bea", handle: "n:7kq2m9" }, " at the kiln."]);
    expect(joined(out)).toBe(input);
  });

  it("links only the first occurrence of a handle", () => {
    const out = linkSummary("Bea and Bea again.", [edge("Bea", "n:b1")], []);
    expect(out).toEqual([{ text: "Bea", handle: "n:b1" }, " and Bea again."]);
  });

  it("prefers the longest name at one position", () => {
    const links = [edge("Old Port", "n:op"), edge("Port", "n:pt")];
    expect(linked(linkSummary("Old Port at dawn", links, []))).toEqual(["Old Port"]);
  });

  it("picks the longest name when a shorter neighbor shares its start", () => {
    const links = [edge("Port", "n:pt"), edge("Port Royal", "n:pr")];
    const out = linkSummary("Port Royal at dawn", links, []);
    expect(out).toEqual([{ text: "Port Royal", handle: "n:pr" }, " at dawn"]);
  });

  it("lets the article name block a shorter neighbor inside it", () => {
    const out = linkSummary("Old Port faces the Port.", [edge("Port", "n:pt")], ["Old Port"]);
    expect(out).toEqual(["Old Port faces the ", { text: "Port", handle: "n:pt" }, "."]);
  });

  it("lets an alias block the same way and never links a neighbor named like the article or an alias", () => {
    const links = [edge("Port", "n:pt"), edge("Alder", "n:al"), edge("Harbor", "n:hb")];
    const out = linkSummary("Alder and Harbor stand by the Old Port.", links, ["Alder", "Old Port", "Harbor"]);
    expect(linked(out)).toEqual([]);
    expect(linked(linkSummary("The Old Port, then Port.", links, ["Old Port"]))).toEqual(["Port"]);
  });

  it("never links ambiguous names and reports them as duplicates", () => {
    const links = [edge("Ana", "n:a1"), edge("Ana", "n:a2")];
    expect(linked(linkSummary("Ana came by.", links, []))).toEqual([]);
    expect(duplicateNames(links, [])).toEqual(new Set(["Ana"]));
  });

  it("lets an ambiguous name block a shorter neighbor inside it", () => {
    const links = [edge("Ana Maria", "n:a1"), edge("Ana Maria", "n:a2"), edge("Maria", "n:m1")];
    expect(linked(linkSummary("Ana Maria and Maria.", links, []))).toEqual(["Maria"]);
    expect(linkSummary("Ana Maria", links, [])).toEqual(["Ana Maria"]);
  });

  it("treats a neighbor named like a reserved label as a duplicate", () => {
    expect(duplicateNames([edge("Alder", "n:al")], ["Alder"])).toEqual(new Set(["Alder"]));
  });

  it("links parallel edges to the same node once", () => {
    const links = [edge("Bea", "n:b1"), edge("Bea", "n:b1", { dir: "in", edge_type: "works_with" })];
    expect(linked(linkSummary("Bea and Bea.", links, []))).toEqual(["Bea"]);
    expect(duplicateNames(links, [])).toEqual(new Set());
  });

  it("respects unicode boundaries", () => {
    const links = [edge("Ana", "n:a1")];
    expect(linkSummary("Anaïs met Ana.", links, [])).toEqual(["Anaïs met ", { text: "Ana", handle: "n:a1" }, "."]);
    expect(linked(linkSummary("Ana's day", links, []))).toEqual(["Ana"]);
    expect(linked(linkSummary("(Ana)", links, []))).toEqual(["Ana"]);
    expect(linked(linkSummary("Banana", links, []))).toEqual([]);
  });

  it("is case-sensitive", () => {
    expect(linkSummary("they will", [edge("Will", "n:w1")], [])).toEqual(["they will"]);
  });

  it("escapes regex metacharacters", () => {
    const out = linkSummary("Joined C++ (club) today", [edge("C++ (club)", "n:cc")], []);
    expect(linked(out)).toEqual(["C++ (club)"]);
  });

  it("ignores one-character and blank names", () => {
    const links = [edge("A", "n:a1"), edge(" ", "n:s1")];
    expect(linkSummary("A cat and a hat", links, [])).toEqual(["A cat and a hat"]);
  });

  it("returns the summary alone when there are no links or no matches", () => {
    expect(linkSummary("Alder", [], [])).toEqual(["Alder"]);
    expect(linkSummary("Cora visited.", [edge("Bea", "n:b1")], [])).toEqual(["Cora visited."]);
    expect(linkSummary("", [edge("Bea", "n:b1")], [])).toEqual([""]);
  });
});
