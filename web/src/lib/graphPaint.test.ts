import { afterEach, describe, expect, it, vi } from "vitest";
import { applyColors, litPairs, paintCenterRing, paintHighlightRing, paintLabel, paintStar, readTheme, truncateLabel, type Theme } from "./graphPaint";
import { starRadius } from "./graphOverview";

const theme: Theme = {
  fills: ["f1", "f2", "f3", "f4", "f5", "f6"],
  edge: "edge",
  link: "link",
  ink: "ink",
  muted: "muted",
  dimmed: "dimmed",
  accent: "accent",
  paper: "paper",
  font: "Test Sans",
};

function fakeCtx() {
  const calls: string[] = [];
  const ctx = {
    font: "",
    lineWidth: 0,
    strokeStyle: "",
    fillStyle: "",
    beginPath: () => calls.push("beginPath"),
    arc: vi.fn(() => calls.push("arc")),
    stroke: () => calls.push("stroke"),
    strokeText: vi.fn(() => calls.push("strokeText")),
    fillText: vi.fn(() => calls.push("fillText")),
  };
  return { ctx: ctx as unknown as CanvasRenderingContext2D, raw: ctx, calls };
}

function colorsFor(center?: string) {
  let colorFn: (n: { handle: string; node_type: string }) => string = () => "";
  const g = {
    nodeColor(fn: typeof colorFn) {
      colorFn = fn;
      return g;
    },
    linkColor: () => g,
    linkWidth: () => g,
  };
  applyColors(g as never, theme, center);
  return colorFn;
}

describe("graphPaint", () => {
  afterEach(() => document.head.querySelectorAll("style").forEach((s) => s.remove()));

  it("readTheme resolves tokens per palette and scheme", () => {
    const style = document.createElement("style");
    style.textContent = `
      :root { --color-ink: #111; --color-ink-2: #222; --graph-link: #666; --color-muted: var(--color-ink-2); --color-accent-2: #333; --color-rule: #555; --color-paper: #fff; --graph-edge: #444; --font-body: Test Sans; --node-1: #a; }
      [data-scheme="dark"] { --color-ink: #eee; }`;
    document.head.append(style);
    expect(readTheme()).toMatchObject({ ink: "#111", link: "#666", muted: "#222", accent: "#333", paper: "#fff", edge: "#444", font: "Test Sans" });
    document.documentElement.dataset.scheme = "dark";
    expect(readTheme()).toMatchObject({ ink: "#eee" });
  });

  it("readTheme uses system colors when forced colors are active", () => {
    vi.stubGlobal("matchMedia", (q: string) => ({ matches: q === "(forced-colors: active)" }));
    const t = readTheme();
    vi.unstubAllGlobals();
    expect(new Set([t.ink, ...t.fills]).size).toBe(1);
    expect(t.paper).toBeTruthy();
    expect(t.accent).not.toBe("");
    expect(t.edge).toBe(t.muted);
    expect(t.link).toBe(t.muted);
    expect(t.dimmed).toBe(t.muted);
  });

  it("colors neighbors muted and the center accent when local, family fills when global", () => {
    const local = colorsFor("n:alder");
    expect(local({ handle: "n:alder", node_type: "Place" })).toBe("accent");
    expect(local({ handle: "n:bea", node_type: "Person" })).toBe("muted");
    const global = colorsFor();
    expect(global({ handle: "n:bea", node_type: "Person" })).toBe(theme.fills[0]);
  });

  const linkPaint = (highlight?: string) => {
    type Link = { source: string | { handle: string }; target: string | { handle: string } };
    let color: (l: Link) => string = () => "";
    let width: (l: Link) => number = () => 0;
    const g = {
      nodeColor: () => g,
      linkColor: (fn: typeof color) => (color = fn),
      linkWidth: (fn: typeof width) => (width = fn),
    };
    applyColors(g as never, theme, "n:alder", highlight);
    return (l: Link) => [color(l), width(l)];
  };

  it("thickens links touching the highlight, by handle or node object", () => {
    const paint = linkPaint("n:bea");
    expect(paint({ source: "n:alder", target: "n:bea" })).toEqual(["accent", 2]);
    expect(paint({ source: { handle: "n:bea" }, target: { handle: "n:alder" } })).toEqual(["accent", 2]);
    expect(paint({ source: { handle: "n:alder" }, target: { handle: "n:ced" } })).toEqual(["edge", 1]);
    expect(linkPaint()({ source: "n:alder", target: "n:bea" })).toEqual(["edge", 1]);
  });

  it("thins global links and fades the ones away from the emphasis", () => {
    const rest = (highlight?: string) => {
      let color: (l: object) => string = () => "";
      let width: (l: object) => number = () => 0;
      const g = { nodeColor: () => g, linkColor: (fn: typeof color) => (color = fn), linkWidth: (fn: typeof width) => (width = fn) };
      applyColors(g as never, theme, undefined, highlight);
      return (l: object) => [color(l), width(l)];
    };
    const link = { source: "n:a0b1c2", target: "n:d3e4f5" };
    expect(rest()(link)).toEqual(["link", 0.6]);
    expect(rest("n:a0b1c2")(link)).toEqual(["accent", 2]);
    expect(rest("n:g6h7j8")(link)).toEqual(["dimmed", 0.6]);
  });

  it("lights only the first lines of a route, in either direction, and fades the rest", () => {
    let color: (l: object) => string = () => "";
    let width: (l: object) => number = () => 0;
    const g = { nodeColor: () => g, linkColor: (fn: typeof color) => (color = fn), linkWidth: (fn: typeof width) => (width = fn) };
    const paint = (count: number) => {
      applyColors(g as never, theme, undefined, undefined, litPairs(["n:c", "n:a", "n:b"], count));
      return [["n:a", "n:c"], ["n:b", "n:a"], ["n:b", "n:c"]].map(([source, target]) => [color({ source, target }), width({ source, target })]);
    };
    expect(paint(0)).toEqual([["dimmed", 0.6], ["dimmed", 0.6], ["dimmed", 0.6]]);
    expect(paint(1)).toEqual([["accent", 2], ["dimmed", 0.6], ["dimmed", 0.6]]);
    expect(paint(2)).toEqual([["accent", 2], ["accent", 2], ["dimmed", 0.6]]);
  });

  describe("paintStar", () => {
    const star = (node_type: "Person" | "Event", emphasis?: "focus" | "dimmed") => {
      const alphas: number[] = [];
      const ctx = {
        globalAlpha: 1,
        fillStyle: "",
        strokeStyle: "",
        lineWidth: 0,
        beginPath: vi.fn(),
        closePath: vi.fn(),
        moveTo: vi.fn(),
        lineTo: vi.fn(),
        arc: vi.fn(),
        stroke: vi.fn(),
        fill: vi.fn(() => alphas.push(ctx.globalAlpha)),
      };
      paintStar(ctx as unknown as CanvasRenderingContext2D, { handle: "n:a0b1c2", name: "Vel", node_type, degree: 4, x: 0, y: 0 }, theme, 1, emphasis);
      return { ctx, alphas };
    };

    it("draws every type as a circle, in the family color", () => {
      for (const [type, fill] of [["Person", "f1"], ["Event", "f3"]] as const) {
        const { ctx } = star(type);
        expect(ctx.arc).toHaveBeenCalledOnce();
        expect(ctx.moveTo).not.toHaveBeenCalled();
        expect(ctx.lineTo).not.toHaveBeenCalled();
        expect(ctx.fillStyle).toBe(fill);
      }
    });

    it("is a flat disc, with no outline", () => {
      expect(star("Event").ctx.stroke).not.toHaveBeenCalled();
    });

    it("rings the focus outside the node", () => {
      const { ctx } = star("Event", "focus");
      expect(ctx.arc.mock.calls[1]?.[2]).toBeCloseTo(starRadius(4, 1) + 3);
      expect(ctx.strokeStyle).toBe("accent");
    });

    it("dims at 0.25 and restores full opacity", () => {
      const { ctx, alphas } = star("Person", "dimmed");
      expect(alphas).toEqual([0.25]);
      expect(ctx.globalAlpha).toBe(1);
    });
  });

  it("paintHighlightRing uses the neighbor radius in accent", () => {
    const { ctx, raw } = fakeCtx();
    paintHighlightRing(ctx, { handle: "n:a", name: "A", node_type: "Place", x: 0, y: 0 }, theme, 2);
    expect(raw.arc).toHaveBeenCalledWith(0, 0, Math.sqrt(1.5) * 4 + 1.5, 0, 2 * Math.PI);
    expect(raw.strokeStyle).toBe("accent");
  });

  it("truncates to 28 code points plus an ellipsis", () => {
    expect(truncateLabel("Old Port")).toBe("Old Port");
    expect(truncateLabel("x".repeat(40))).toBe(`${"x".repeat(28)}…`);
    expect(truncateLabel("🌲".repeat(40))).toBe(`${"🌲".repeat(28)}…`);
  });

  it("paintLabel sizes by scale and strokes before filling", () => {
    const { ctx, raw, calls } = fakeCtx();
    paintLabel(ctx, { handle: "n:bea", name: "x".repeat(40), node_type: "Person", x: 5, y: 5 }, theme, 2, false);
    expect(raw.font).toBe("6px Test Sans");
    expect(raw.strokeText).toHaveBeenCalledWith(`${"x".repeat(28)}…`, 5, expect.any(Number));
    expect(calls.indexOf("strokeText")).toBeLessThan(calls.indexOf("fillText"));
    const center = fakeCtx();
    paintLabel(center.ctx, { handle: "n:alder", name: "Alder", node_type: "Place", x: 0, y: 0 }, theme, 1, true);
    expect(center.raw.font).toBe("13px Test Sans");
  });

  it("paintCenterRing offsets by 3 screen px in accent", () => {
    const { ctx, raw } = fakeCtx();
    paintCenterRing(ctx, { handle: "n:a", name: "A", node_type: "Place", x: 0, y: 0 }, theme, 2);
    expect(raw.arc).toHaveBeenCalledWith(0, 0, Math.sqrt(3) * 4 + 1.5, 0, 2 * Math.PI);
    expect(raw.strokeStyle).toBe("accent");
  });
});
