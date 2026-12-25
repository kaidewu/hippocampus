import { describe, expect, it } from "vitest";
import type { GraphNode } from "../types/api";
import { around, findByName, reachable, shortestPath, withoutUnlinked, type VisibleGraph } from "./graphFocus";

const node = (handle: string, name = handle, degree = 0): GraphNode => ({ handle, name, node_type: "Person", degree });
const link = (pair: string) => ({ source: pair[0]!, target: pair[1]!, relations: [{ dir: "out" as const, edge_type: "related_to" }] });
/** Chain a-b-c-d-e, triangle a-f-g, pair h-i, isolated j. */
const graph: VisibleGraph = {
  nodes: [..."abcdefghij"].map((h) => node(h, h, h === "j" ? 40 : 1)),
  links: ["ab", "bc", "cd", "de", "af", "fg", "ga", "hi"].map(link),
};
const handles = (g: VisibleGraph) => g.nodes.map((n) => n.handle).join("");

describe("reachable and around", () => {
  it("ends on a cycle and counts each page once", () => {
    expect([...reachable(graph.links, "f")].sort().join("")).toBe("abcdefg");
  });

  it("keeps node order and every link between kept pages", () => {
    expect([1, 2, 3].map((n) => handles(around(graph, "a", n as 1 | 2 | 3)))).toEqual(["abfg", "abcfg", "abcdfg"]);
    expect(handles(around(graph, "a", "group"))).toBe("abcdefg");
    expect(around(graph, "a", 1).links).toEqual(["ab", "af", "fg", "ga"].map(link));
  });

  it("isolates an unlinked root", () => {
    expect(handles(around(graph, "j", "group"))).toBe("j");
  });

  it("does not cross a hidden intermediate", () => {
    const hidden = { nodes: graph.nodes.filter((n) => n.handle !== "c"), links: graph.links.filter((l) => l.source !== "c" && l.target !== "c") };
    expect(handles(around(hidden, "a", "group"))).toBe("abfg");
  });

  it("judges unlinked pages by visible links, not stored degree", () => {
    expect(handles(withoutUnlinked(graph))).toBe("abcdefghi");
  });
});

describe("findByName", () => {
  const nodes = ["Old Árbol", "Arbol house", "Sarbola", "arbol", "Arbol", "Pine"].map((name, i) => node(`n${i}`, name));
  const found = (text: string) => findByName(nodes, text).map((n) => n.handle);

  it("ranks exact, prefix, word start, elsewhere, and keeps ties in order", () => {
    expect(found("  ÁRBOL ")).toEqual(["n3", "n4", "n1", "n0", "n2"]);
  });

  it("treats blank and unmatched text as nothing, and pattern characters literally", () => {
    expect(found("   ")).toEqual([]);
    expect(found("zzz")).toEqual([]);
    expect(found(".*")).toEqual([]);
  });
});

describe("shortestPath", () => {
  const walk = (pairs: string[], from: string, to: string) => shortestPath(pairs.map(link), from, to)?.map((s) => s.from + s.to);

  it("takes the short route over a long one listed first", () => {
    expect(walk(["ab", "bc", "cd", "ae", "ed"], "a", "d")).toEqual(["ae", "ed"]);
    expect(walk(["ab", "bc", "cd", "de", "af", "fg", "ga"], "a", "g")).toEqual(["ag"]);
  });

  it("walks a link backwards and keeps its stored direction", () => {
    expect(shortestPath([link("ab")], "b", "a")).toEqual([{ from: "b", to: "a", relations: [{ from: "a", edge_type: "related_to", to: "b" }] }]);
  });

  it("keeps every parallel relation, each with its own direction", () => {
    const links = [{ source: "a", target: "b", relations: [{ dir: "in" as const, edge_type: "friend_of" }, { dir: "out" as const, edge_type: "related_to" }] }];
    expect(shortestPath(links, "a", "b")![0]!.relations).toEqual([
      { from: "b", edge_type: "friend_of", to: "a" },
      { from: "a", edge_type: "related_to", to: "b" },
    ]);
  });

  it("tells the same page from no route", () => {
    expect(walk(["ab"], "a", "a")).toEqual([]);
    expect(walk(["ab"], "j", "j")).toEqual([]);
    expect(walk(["ab", "hi"], "a", "h")).toBeUndefined();
    expect(walk(["ab"], "a", "j")).toBeUndefined();
    expect(walk(["ab"], "j", "a")).toBeUndefined();
  });

  it("does not cross a hidden intermediate", () => {
    expect(walk(["ab", "de"], "a", "e")).toBeUndefined();
  });

  it("breaks a tie by link order", () => {
    expect(walk(["ab", "ac", "bd", "cd"], "a", "d")).toEqual(["ab", "bd"]);
    expect(walk(["ac", "ab", "cd", "bd"], "a", "d")).toEqual(["ac", "cd"]);
  });
});
