import { describe, expect, it } from "vitest";
import type { GraphResponse } from "../types/api";
import { hiddenTypes, hitRadius, linksLabel, nodeVal, tip, visibleGraph } from "./graphModel";

const data: GraphResponse = {
  total: 3,
  nodes: [
    { handle: "n:aaa", name: "Me", node_type: "Self", degree: 2 },
    { handle: "n:bbb", name: "Ada", node_type: "Person", degree: 1 },
    { handle: "n:ccc", name: "Rain", node_type: "Theme", degree: 1 },
  ],
  links: [
    { source: "n:aaa", target: "n:bbb" },
    { source: "n:aaa", target: "n:ccc" },
  ],
};

describe("graphModel", () => {
  it("hides Self by default and shows it with self=show", () => {
    expect([...hiddenTypes({})]).toEqual(["Self"]);
    expect(hiddenTypes({ self: "show" }).has("Self")).toBe(false);
    expect(hiddenTypes({ hide: "Theme,Term" })).toEqual(new Set(["Theme", "Term", "Self"]));
  });

  it("drops links whose endpoint is hidden", () => {
    expect(visibleGraph(data, hiddenTypes({ self: "show" }))).toEqual({ nodes: data.nodes, links: data.links });
    const none = visibleGraph(data, hiddenTypes({}));
    expect(none.nodes.map((n) => n.handle)).toEqual(["n:bbb", "n:ccc"]);
    expect(none.links).toEqual([]);
    const noTheme = visibleGraph(data, hiddenTypes({ hide: "Theme", self: "show" }));
    expect(noTheme.links).toEqual([{ source: "n:aaa", target: "n:bbb" }]);
  });

  it("nodeVal grows monotonically", () => {
    const vals = [0, 1, 4, 25, 100, 400].map(nodeVal);
    expect(vals).toEqual([...vals].sort((a, b) => a - b));
    expect(new Set(vals).size).toBe(vals.length);
  });

  it("hitRadius never drops below 6 screen px", () => {
    expect(hitRadius(1, 1)).toBe(6);
    expect(hitRadius(1, 0.5)).toBe(12);
    expect(hitRadius(100, 1)).toBe(40);
  });

  it("labels links in singular and plural", () => {
    expect(linksLabel(1)).toBe("1 link");
    expect(linksLabel(3)).toBe("3 links");
  });

  it("tip shows name, type and links as text only", () => {
    const el = tip({ name: "Ada", node_type: "Person", degree: 3 });
    expect(el.textContent).toBe("AdaPerson · 3 links");
    const evil = tip({ name: "<img src=x>", node_type: "Person", degree: 0 });
    expect(evil.textContent).toContain("<img src=x>");
    expect(evil.querySelector("img")).toBeNull();
  });
});
