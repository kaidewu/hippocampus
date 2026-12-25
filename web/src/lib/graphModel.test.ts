import { describe, expect, it } from "vitest";
import type { GraphResponse, NodeDetail } from "../types/api";
import { PAN_STEP_PX, ZOOM_STEP, hiddenTypes, hitRadius, keyCommand, labelsVisible, linksLabel, localGraph, nodeVal, panTarget, tip, visibleGraph } from "./graphModel";

const data: GraphResponse = {
  total: 3,
  nodes: [
    { handle: "n:aaa", name: "Me", node_type: "Self", degree: 2 },
    { handle: "n:bbb", name: "Ada", node_type: "Person", degree: 1 },
    { handle: "n:ccc", name: "Rain", node_type: "Theme", degree: 1 },
  ],
  links: [
    { source: "n:aaa", target: "n:bbb", relations: [{ dir: "out" as const, edge_type: "related_to" }] },
    { source: "n:aaa", target: "n:ccc", relations: [{ dir: "out" as const, edge_type: "related_to" }] },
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
    expect(noTheme.links).toEqual([{ source: "n:aaa", target: "n:bbb", relations: [{ dir: "out" as const, edge_type: "related_to" }] }]);
  });

  it("nodeVal grows monotonically", () => {
    const vals = [0, 1, 4, 25, 100, 400].map(nodeVal);
    expect(vals).toEqual([...vals].sort((a, b) => a - b));
    expect(new Set(vals).size).toBe(vals.length);
  });

  it("hitRadius keeps the painted radius but never drops under the screen floor", () => {
    expect(hitRadius(4, 1, 6)).toBe(6);
    expect(hitRadius(4, 0.5, 12)).toBe(24);
    expect(hitRadius(40, 1, 6)).toBe(40);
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

  it("hitRadius takes a custom minimum", () => {
    expect(hitRadius(1, 1, 12)).toBe(12);
    expect(hitRadius(1, 2, 12)).toBe(6);
  });

  describe("localGraph", () => {
    const edge = (other_handle: string, other_name: string, type = "knows") => ({
      type,
      other_handle,
      other_name,
      other_type: "Person" as const,
      note: null,
    });
    const article = (links: unknown[]): NodeDetail =>
      ({ handle: "n:alder", name: "Alder", node_type: "Place", summary: null, aliases: [], redirected_from: null, links }) as NodeDetail;

    it("puts the center first, neighbors in stored order, links from center, no degree", () => {
      const g = localGraph(article([edge("n:bea", "Bea"), edge("n:ced", "Ced")]));
      expect(g.nodes.map((n) => n.handle)).toEqual(["n:alder", "n:bea", "n:ced"]);
      expect(g.links).toEqual([
        { source: "n:alder", target: "n:bea" },
        { source: "n:alder", target: "n:ced" },
      ]);
      expect(g.nodes.every((n) => !("degree" in n))).toBe(true);
    });

    it("collapses parallel edges and both directions", () => {
      const g = localGraph(article([edge("n:bea", "Bea", "knows"), edge("n:bea", "Bea", "lives_with"), edge("n:dov", "Dov")]));
      expect(g.nodes.map((n) => n.handle)).toEqual(["n:alder", "n:bea", "n:dov"]);
      expect(g.links).toHaveLength(2);
    });

    it("keeps Self as a neighbor", () => {
      const self = { ...edge("n:self", "Me"), other_type: "Self" as const };
      expect(localGraph(article([self])).nodes[1]).toEqual({ handle: "n:self", name: "Me", node_type: "Self" });
    });

    it("gives one node and no links for an isolated article", () => {
      expect(localGraph(article([]))).toEqual({
        nodes: [{ handle: "n:alder", name: "Alder", node_type: "Place" }],
        links: [],
      });
    });
  });

  describe("keyCommand", () => {
    const key = (k: string, mods: Partial<Record<"ctrlKey" | "metaKey" | "altKey", boolean>> = {}) =>
      keyCommand({ key: k, ctrlKey: false, metaKey: false, altKey: false, ...mods });

    it("maps arrows, zoom and fit", () => {
      expect(key("ArrowLeft")).toEqual({ pan: [-PAN_STEP_PX, 0] });
      expect(key("ArrowRight")).toEqual({ pan: [PAN_STEP_PX, 0] });
      expect(key("ArrowUp")).toEqual({ pan: [0, -PAN_STEP_PX] });
      expect(key("ArrowDown")).toEqual({ pan: [0, PAN_STEP_PX] });
      expect(key("+")).toEqual({ zoom: ZOOM_STEP });
      expect(key("=")).toEqual({ zoom: ZOOM_STEP });
      expect(key("-")).toEqual({ zoom: 1 / ZOOM_STEP });
      expect(key("_")).toEqual({ zoom: 1 / ZOOM_STEP });
      expect(key("0")).toBe("fit");
    });

    it("ignores unmapped keys and any modifier", () => {
      expect(key("a")).toBeNull();
      expect(key("Tab")).toBeNull();
      for (const m of ["ctrlKey", "metaKey", "altKey"] as const) expect(key("+", { [m]: true })).toBeNull();
    });
  });

  it("panTarget divides the screen delta by the zoom", () => {
    expect(panTarget({ x: 10, y: 20 }, 2, 48, -48)).toEqual({ x: 34, y: -4 });
  });

  it("labelsVisible depends on count and scale", () => {
    expect(labelsVisible(24, 0.1)).toBe(true);
    expect(labelsVisible(25, 1.59)).toBe(false);
    expect(labelsVisible(25, 1.6)).toBe(true);
  });
});
