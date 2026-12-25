import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { starRadius } from "../lib/graphOverview";
import type { GraphNode, GraphResponse } from "../types/api";
import { GraphCanvas } from "./GraphCanvas";

const LABEL = "Graph of 2 entities and 1 link.";
const HELP = "Drag to pan.";

type Call = [string, unknown[]];
const fake = vi.hoisted(() => {
  const state = { calls: [] as Call[], throwOnNew: false, news: 0 };
  const make = () => {
    const proxy: object = new Proxy({}, {
      get: (_t, name) => {
        if (typeof name === "symbol" || name === "then") return undefined;
        return (...args: unknown[]) => {
          state.calls.push([name, args]);
          if (args.length === 0 && name === "zoom") return 1;
          if (args.length === 0 && name === "graphData") return state.calls.filter(([n, a]: Call) => n === "graphData" && a.length > 0).at(-1)?.[1][0];
          if (args.length === 0 && name === "centerAt") return { x: 0, y: 0 };
          if (name === "getGraphBbox") return { x: [0, 10], y: [20, 40] };
          return proxy;
        };
      },
    });
    return proxy;
  };
  return { state, make };
});
vi.mock("force-graph", () => ({
  default: function ForceGraph() {
    if (fake.state.throwOnNew) throw new Error("boom");
    fake.state.news += 1;
    return fake.make();
  },
}));

const calls = (name: string) => fake.state.calls.filter(([n]) => n === name).map(([, args]) => args);
const last = <T,>(name: string) => calls(name).at(-1)?.[0] as T;

type Listener = (e: { matches: boolean }) => void;
const listeners: Record<string, Listener[]> = {};
function stubMedia(matches: Record<string, boolean>) {
  Object.keys(listeners).forEach((k) => delete listeners[k]);
  vi.stubGlobal("matchMedia", (q: string) => ({
    matches: matches[q] ?? false,
    addEventListener: (_: string, l: Listener) => (listeners[q] ??= []).push(l),
    removeEventListener: (_: string, l: Listener) => (listeners[q] = (listeners[q] ?? []).filter((x) => x !== l)),
  }));
}
const REDUCED = "(prefers-reduced-motion: reduce)";
const FORCED = "(forced-colors: active)";

const nodes: GraphNode[] = [
  { handle: "n:a1", name: "Marta Vega", node_type: "Person", degree: 2 },
  { handle: "n:b2", name: "Clay Studio", node_type: "Place", degree: 1 },
];
const graph: Pick<GraphResponse, "nodes" | "links"> = { nodes, links: [{ source: "n:a1", target: "n:b2", relations: [{ dir: "out" as const, edge_type: "related_to" }] }] };

type Props = Parameters<typeof GraphCanvas>[0];
const props = (over: Partial<Props> = {}): Props => ({ graph, onOpen: () => {}, label: LABEL, help: HELP, ...over });

async function mount(over: Partial<Props> = {}) {
  const view = render(<GraphCanvas {...props(over)} />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Fit to view" })).toBeEnabled());
  // The data effect is passive, so it can still be pending when the button enables.
  await waitFor(() => expect(calls("graphData")).not.toHaveLength(0));
  return view;
}

beforeEach(() => {
  fake.state.calls.length = 0;
  fake.state.throwOnNew = false;
  fake.state.news = 0;
  stubMedia({});
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("GraphCanvas", () => {
  it("reports a click on a line with its two ends, but not the end of a pan", async () => {
    const onInspect = vi.fn();
    await mount({ onInspect });
    type Click = (link: unknown, up: { clientX: number; clientY: number }, down: { clientX: number; clientY: number }) => void;
    const click = last<Click>("onLinkClick");
    const link = { source: nodes[0], target: "n:b2" };
    click(link, { clientX: 16, clientY: 10 }, { clientX: 10, clientY: 10 });
    expect(onInspect).not.toHaveBeenCalled();
    click(link, { clientX: 14, clientY: 13 }, { clientX: 10, clientY: 10 });
    expect(onInspect).toHaveBeenCalledExactlyOnceWith("n:a1", "n:b2");
    expect(calls("onBackgroundClick")).toHaveLength(0);
  });

  it("the local map registers no link click", async () => {
    await mount({ center: "n:a1", mode: "inline" });
    expect(calls("onLinkClick")).toHaveLength(0);
  });

  it("default motion settles for at most 4.5 s with drag on", async () => {
    await mount();
    expect(last("warmupTicks")).toBe(0);
    expect(last("cooldownTicks")).toBe(300);
    expect(last("cooldownTime")).toBe(4500);
    expect(last("enableNodeDrag")).toBe(true);
  });

  it("reduced motion is a static warmed-up layout without drag", async () => {
    stubMedia({ [REDUCED]: true });
    await mount();
    expect(last("warmupTicks")).toBe(135);
    expect(last("d3AlphaDecay")).toBe(0.05);
    expect(last("cooldownTicks")).toBe(0);
    expect(last("enableNodeDrag")).toBe(false);
  });

  it("re-applies motion when the media query changes", async () => {
    await mount();
    act(() => listeners[REDUCED]?.forEach((l) => l({ matches: true })));
    expect(last("cooldownTicks")).toBe(0);
    expect(last("enableNodeDrag")).toBe(false);
  });

  it("exposes a focusable described map group only once ready", async () => {
    render(<GraphCanvas {...props()} />);
    const group = screen.getByRole("group", { name: LABEL });
    expect(group).toHaveAttribute("tabindex", "-1");
    expect(group).not.toHaveAttribute("aria-describedby");
    expect(group).toHaveAttribute("aria-roledescription", "interactive map");
    await waitFor(() => expect(group).toHaveAttribute("tabindex", "0"));
    expect(group).toHaveAttribute("aria-describedby");
  });

  it("opens a node on click", async () => {
    const onOpen = vi.fn();
    await mount({ onOpen });
    last<(n: GraphNode) => void>("onNodeClick")(nodes[0]!);
    expect(onOpen).toHaveBeenCalledWith("n:a1");
  });

  it("draws global nodes without an outline", async () => {
    await mount();
    const stroke = vi.fn();
    const ctx = { beginPath: vi.fn(), arc: vi.fn(), fill: vi.fn(), stroke };
    last<(n: object, c: object, s: number) => void>("nodeCanvasObject")({ ...nodes[0], x: 1, y: 2 }, ctx, 2);
    expect(stroke).not.toHaveBeenCalled();
  });

  const paint = () => last<(n: object, c: object, s: number) => void>("nodeCanvasObject");
  const setScheme = (v: string) => act(async () => { document.documentElement.dataset.scheme = v; await Promise.resolve(); });

  it("re-applies colors when the scheme or palette changes", async () => {
    await mount();
    const colors = calls("nodeColor").length;
    const edges = calls("linkColor").length;
    await setScheme("dark");
    expect(calls("nodeColor").length).toBe(colors + 1);
    expect(calls("linkColor").length).toBe(edges + 1);
    await act(async () => { document.documentElement.dataset.palette = "tide"; await Promise.resolve(); });
    expect(calls("nodeColor").length).toBe(colors + 2);
    expect(calls("graphData")).toHaveLength(1);
    expect(fake.state.news).toBe(1);
  });

  it("stops observing after unmount", async () => {
    const { unmount } = await mount();
    unmount();
    const colors = calls("nodeColor").length;
    await setScheme("dark");
    expect(calls("nodeColor")).toHaveLength(colors);
  });

  it("keeps node objects across rerenders and skips graphData for the same graph", async () => {
    const { rerender } = await mount();
    const first = (last<{ nodes: object[] }>("graphData")).nodes[0];
    rerender(<GraphCanvas {...props()} />);
    expect(calls("graphData")).toHaveLength(1);
    rerender(<GraphCanvas {...props({ graph: { ...graph } })} />);
    expect(calls("graphData")).toHaveLength(2);
    expect(last<{ nodes: object[] }>("graphData").nodes[0]).toBe(first);
  });

  it("destroys the graph on unmount", async () => {
    const { unmount } = await mount();
    unmount();
    expect(calls("_destructor")).toHaveLength(1);
  });

  it("shows an error with Retry when the graph cannot be built", async () => {
    fake.state.throwOnNew = true;
    render(<GraphCanvas {...props()} />);
    expect(await screen.findByText("Could not load the graph view.")).toBeInTheDocument();
    fake.state.throwOnNew = false;
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Fit to view" })).toBeEnabled());
    expect(screen.queryByText("Could not load the graph view.")).not.toBeInTheDocument();
  });

  it("labels the canvas with counts and fits on demand", async () => {
    await mount();
    const group = screen.getByRole("group", { name: LABEL });
    expect(group).toHaveAccessibleDescription(HELP);
    expect(group).toHaveAttribute("tabindex", "0");
    await userEvent.click(screen.getByRole("button", { name: "Fit to view" }));
    expect(calls("zoomToFit").at(-1)).toEqual([400, 24]);
  });

  describe("highlight", () => {
    const widthOf = () => last<(l: object) => number>("linkWidth")(graph.links[0]!);
    const many: Props["graph"] = {
      nodes: Array.from({ length: 30 }, (_, i) => ({ handle: `n:x${i}`, name: `Page ${i}`, node_type: "Person", degree: 1 })),
      links: [],
    };

    it("keys nodes by handle so links resolve", async () => {
      await mount();
      expect(last("nodeId")).toBe("handle");
    });

    it("paints the highlight from the first build", async () => {
      await mount({ center: "n:a1", highlight: "n:b2" });
      expect(widthOf()).toBe(2);
    });

    it("recolors and wakes a paused map on change, without new data", async () => {
      const { rerender } = await mount({ center: "n:a1" });
      expect(widthOf()).toBe(1);
      vi.useFakeTimers();
      act(() => last<() => void>("onEngineStop")());
      act(() => { vi.advanceTimersByTime(1000); });
      const [resumes, fits] = [calls("resumeAnimation").length, calls("zoomToFit").length];
      rerender(<GraphCanvas {...props({ center: "n:a1", highlight: "n:b2" })} />);
      expect(widthOf()).toBe(2);
      expect(calls("resumeAnimation")).toHaveLength(resumes + 1);
      await act(async () => { document.documentElement.dataset.scheme = "dark"; await Promise.resolve(); });
      expect(widthOf()).toBe(2);
      rerender(<GraphCanvas {...props({ center: "n:a1" })} />);
      expect(widthOf()).toBe(1);
      expect(calls("graphData")).toHaveLength(1);
      expect(calls("zoomToFit")).toHaveLength(fits);
      expect(fake.state.news).toBe(1);
    });

    it("rings and labels the highlighted neighbor even when labels are hidden", async () => {
      const { rerender } = await mount({ graph: many, center: "n:x0" });
      const ctx = { beginPath: vi.fn(), arc: vi.fn(), stroke: vi.fn(), strokeText: vi.fn(), fillText: vi.fn() };
      const draw = () => paint()({ ...many.nodes[1], x: 0, y: 0 }, ctx, 1);
      draw();
      expect(ctx.fillText).not.toHaveBeenCalled();
      rerender(<GraphCanvas {...props({ graph: many, center: "n:x0", highlight: "n:x1" })} />);
      draw();
      expect(ctx.stroke).toHaveBeenCalledOnce();
      expect(ctx.fillText).toHaveBeenCalledWith("Page 1", 0, expect.any(Number));
    });
  });

  describe("camera and lifecycle", () => {
    type IoCallback = (entries: { isIntersecting: boolean }[]) => void;
    let ioCallbacks: IoCallback[] = [];
    let resizeCallbacks: (() => void)[] = [];
    const stubObservers = () => {
      ioCallbacks = [];
      resizeCallbacks = [];
      vi.stubGlobal("IntersectionObserver", class {
        constructor(cb: IoCallback) { ioCallbacks.push(cb); }
        observe() {}
        unobserve() {}
        disconnect() {}
      });
      vi.stubGlobal("ResizeObserver", class {
        constructor(cb: () => void) { resizeCallbacks.push(cb); }
        observe() {}
        disconnect() {}
      });
    };
    const intersect = (isIntersecting: boolean) => act(() => ioCallbacks.forEach((cb) => cb([{ isIntersecting }])));
    const setSize = (w: number, h: number) => {
      Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => w });
      Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => h });
    };
    afterEach(() => {
      Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
      Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
    });
    const stop = () => act(() => last<() => void>("onEngineStop")());
    const fitCalls = () => calls("zoomToFit").length;
    const mountControlled = async (over: Partial<Props> = {}) => {
      stubObservers();
      const view = render(<GraphCanvas {...props(over)} />);
      await intersect(true);
      await waitFor(() => expect(screen.getByRole("button", { name: "Fit to view" })).toBeEnabled());
      return view;
    };

    it("applies the zoom bounds", async () => {
      await mount();
      expect(last("minZoom")).toBe(0.05);
      expect(last("maxZoom")).toBe(8);
    });

    it("loads the chunk only after the stage intersects", async () => {
      stubObservers();
      render(<GraphCanvas {...props()} />);
      await act(() => Promise.resolve());
      expect(fake.state.news).toBe(0);
      await intersect(true);
      await waitFor(() => expect(fake.state.news).toBe(1));
    });

    it("pauses when hidden and resumes without rebuilding", async () => {
      await mountControlled();
      const [pauses, resumes] = [calls("pauseAnimation").length, calls("resumeAnimation").length];
      await intersect(false);
      expect(calls("pauseAnimation")).toHaveLength(pauses + 1);
      await intersect(true);
      expect(calls("resumeAnimation")).toHaveLength(resumes + 1);
      expect(calls("graphData")).toHaveLength(1);
      expect(fake.state.news).toBe(1);
    });

    it("pauses when idle and wakes on pointer entry or a theme change", async () => {
      const { container } = await mountControlled();
      vi.useFakeTimers();
      const [pauses, resumes, colors] = [calls("pauseAnimation").length, calls("resumeAnimation").length, calls("nodeColor").length];
      stop();
      act(() => { vi.advanceTimersByTime(1000); });
      expect(calls("pauseAnimation")).toHaveLength(pauses + 1);
      await act(async () => { document.documentElement.dataset.scheme = "dark"; await Promise.resolve(); });
      expect(calls("resumeAnimation")).toHaveLength(resumes + 1);
      expect(calls("nodeColor")).toHaveLength(colors + 1);
      act(() => { vi.advanceTimersByTime(1000); });
      expect(calls("pauseAnimation")).toHaveLength(pauses + 2);
      fireEvent.pointerEnter(container.querySelector(".graph-stage") as Element);
      expect(calls("resumeAnimation")).toHaveLength(resumes + 2);
      act(() => { vi.advanceTimersByTime(5000); });
      expect(calls("pauseAnimation")).toHaveLength(pauses + 2);
    });

    it("maps handled keys to camera moves and ignores the rest", async () => {
      await mountControlled();
      const group = screen.getByRole("group", { name: LABEL });
      expect(fireEvent.keyDown(group, { key: "ArrowRight" })).toBe(false);
      expect(calls("centerAt").filter((a) => a.length === 3)).toEqual([[48, 0, 160]]);
      fireEvent.keyDown(group, { key: "+" });
      expect(calls("zoom").filter((a) => a.length === 2)).toEqual([[1.25, 160]]);
      fireEvent.keyDown(group, { key: "0" });
      expect(calls("zoomToFit").at(-1)).toEqual([400, 24]);
      const before = fake.state.calls.length;
      expect(fireEvent.keyDown(group, { key: "a" })).toBe(true);
      expect(fireEvent.keyDown(group, { key: "ArrowRight", ctrlKey: true })).toBe(true);
      expect(fake.state.calls).toHaveLength(before);
    });

    it("makes camera moves instant under reduced motion", async () => {
      stubMedia({ [REDUCED]: true });
      await mountControlled();
      const group = screen.getByRole("group", { name: LABEL });
      fireEvent.keyDown(group, { key: "ArrowDown" });
      fireEvent.keyDown(group, { key: "-" });
      expect(calls("centerAt").at(-1)).toEqual([0, 48, 0]);
      expect(calls("zoom").at(-1)).toEqual([0.8, 0]);
      fireEvent.keyDown(group, { key: "0" });
      expect(calls("zoomToFit").at(-1)).toEqual([0, 24]);
    });

    it("marks zoom buttons aria-disabled at the bounds and keeps them focusable", async () => {
      await mountControlled();
      const zoomIn = screen.getByRole("button", { name: "Zoom in" });
      const zoomOut = screen.getByRole("button", { name: "Zoom out" });
      zoomIn.focus();
      act(() => last<(t: { k: number }) => void>("onZoomEnd")({ k: 8 }));
      expect(zoomIn).toHaveAttribute("aria-disabled", "true");
      expect(zoomIn).toBeEnabled();
      expect(zoomIn).toHaveFocus();
      expect(zoomOut).toHaveAttribute("aria-disabled", "false");
      const before = calls("zoom").length;
      await userEvent.click(zoomIn);
      expect(calls("zoom")).toHaveLength(before);
      act(() => last<(t: { k: number }) => void>("onZoomEnd")({ k: 0.05 }));
      expect(zoomOut).toHaveAttribute("aria-disabled", "true");
      expect(zoomIn).toHaveAttribute("aria-disabled", "false");
    });

    it("re-reads the theme when forced colors toggle and cleans up", async () => {
      const view = await mountControlled();
      const before = calls("linkColor").length;
      act(() => listeners[FORCED]?.forEach((l) => l({ matches: true })));
      expect(calls("linkColor").length).toBeGreaterThan(before);
      view.unmount();
      expect(listeners[FORCED] ?? []).toHaveLength(0);
    });

    it("zooms through the toolbar", async () => {
      await mountControlled();
      await userEvent.click(screen.getByRole("button", { name: "Zoom in" }));
      expect(calls("zoom").at(-1)).toEqual([1.25, 160]);
    });

    it("waits for a real size before fitting", async () => {
      await mountControlled();
      stop();
      expect(fitCalls()).toBe(0);
      setSize(300, 200);
      act(() => resizeCallbacks.forEach((cb) => cb()));
      expect(fitCalls()).toBe(1);
    });

    it("refits when the center changes but not when only the graph does", async () => {
      setSize(300, 200);
      const { rerender } = await mountControlled();
      stop();
      expect(fitCalls()).toBe(1);
      rerender(<GraphCanvas {...props({ graph: { ...graph } })} />);
      stop();
      expect(fitCalls()).toBe(1);
      rerender(<GraphCanvas {...props({ graph: { ...graph }, center: "n:a1" })} />);
      stop();
      expect(fitCalls()).toBe(2);
    });

    it("seeds and saves positions, never writing NaN", async () => {
      const positions = new Map([["n:a1", { x: 10, y: 20 }]]);
      await mountControlled({ positions });
      const [a1, b2] = last<{ nodes: { x?: number; y?: number }[] }>("graphData").nodes;
      expect([a1?.x, a1?.y]).toEqual([10, 20]);
      Object.assign(a1!, { x: 5, y: 6 });
      Object.assign(b2!, { x: Number.NaN, y: 1 });
      stop();
      expect(positions.get("n:a1")).toEqual({ x: 5, y: 6, degree: 2 });
      expect(positions.has("n:b2")).toBe(false);
    });

    it("lets one finger pan except in the inline map, without rebuilding", async () => {
      const one = { touches: [{}] } as unknown as MouseEvent;
      const two = { touches: [{}, {}] } as unknown as MouseEvent;
      const { rerender } = await mountControlled({ mode: "inline" });
      const allowed = last<(e: MouseEvent) => boolean>("enablePanInteraction");
      expect([allowed(one), allowed(two), allowed(new MouseEvent("mousedown"))]).toEqual([false, true, true]);
      rerender(<GraphCanvas {...props({ mode: "expanded" })} />);
      expect(allowed(one)).toBe(true);
      expect(fake.state.news).toBe(1);
    });

    it("draws labels locally, shows no tooltip and still opens neighbors", async () => {
      const onOpen = vi.fn();
      await mountControlled({ center: "n:a1", onOpen });
      expect(last<(n: GraphNode) => unknown>("nodeLabel")(nodes[1]!)).toBe("");
      last<(n: GraphNode) => void>("onNodeClick")(nodes[1]!);
      expect(onOpen).toHaveBeenCalledWith("n:b2");
      const ctx = { beginPath: vi.fn(), arc: vi.fn(), stroke: vi.fn(), strokeText: vi.fn(), fillText: vi.fn() };
      const paintNode = last<(n: object, c: object, s: number) => void>("nodeCanvasObject");
      paintNode({ ...nodes[0], x: 0, y: 0 }, ctx, 1);
      expect(ctx.stroke).toHaveBeenCalledOnce();
      expect(ctx.fillText).toHaveBeenCalledWith("Marta Vega", 0, expect.any(Number));
      paintNode({ ...nodes[1], x: 0, y: 0 }, ctx, 1);
      expect(ctx.fillText).toHaveBeenLastCalledWith("Clay Studio", 0, expect.any(Number));
      expect(ctx.stroke).toHaveBeenCalledOnce();
    });
  });
});

describe("GraphCanvas overview", () => {
  type Placed = GraphNode & { x?: number; y?: number };
  type Painter = (n: object, c: object, k: number) => void;
  const data = () => last<{ nodes: Placed[] }>("graphData").nodes;
  const group = () => screen.getByRole("group", { name: LABEL });
  const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms));
  const hoverNode = (i: number | null) => act(() => last<(n: object | null) => void>("onNodeHover")(i === null ? null : data()[i]!));
  const mouse = (type: "pointerMove" | "pointerLeave" | "pointerDown", pointerType = "mouse") => fireEvent[type](group(), { pointerType });
  const linkWidth = () => last<(l: object) => number>("linkWidth")(graph.links[0]!);
  const colorings = () => calls("linkWidth").length;
  const painted = (i: number) => {
    const alphas: number[] = [];
    const ctx = {
      beginPath: vi.fn(), arc: vi.fn(), fill: vi.fn(() => alphas.push(ctx.globalAlpha)), stroke: vi.fn(),
      moveTo: vi.fn(), lineTo: vi.fn(), closePath: vi.fn(), globalAlpha: 1,
    };
    last<Painter>("nodeCanvasObject")({ x: 0, y: 0, ...data()[i]! }, ctx, 1);
    return { alpha: alphas[0], strokes: ctx.stroke.mock.calls.length };
  };
  const extra: Props["graph"] = {
    nodes: [...nodes, { handle: "n:c3", name: "Lone", node_type: "Self", degree: 0 }],
    links: graph.links,
  };

  it("installs forces, the label pass and dead link targets on the global map only", async () => {
    const view = await mount();
    expect(calls("d3Force").map((a) => a[0]).filter((n) => n !== "center")).toEqual(["charge", "link", "gravity", "collide"]);
    expect(calls("strength")).toEqual([[-40]]);
    expect(calls("distanceMax")).toEqual([[250]]);
    expect(calls("onRenderFramePost")).toHaveLength(1);
    expect(last<() => string>("nodeCanvasObjectMode")()).toBe("replace");
    expect(calls("linkPointerAreaPaint")).toHaveLength(1);
    view.unmount();
    fake.state.calls.length = 0;
    await mount({ center: "n:a1" });
    for (const name of ["d3Force", "onRenderFramePost", "linkPointerAreaPaint", "onNodeHover", "onEngineTick"]) expect(calls(name)).toHaveLength(0);
    expect(last<() => string>("nodeCanvasObjectMode")()).toBe("after");
  });

  it("draws nothing for a node the layout has not placed yet", async () => {
    await mount();
    const arc = vi.fn();
    last<Painter>("nodeCanvasObject")({ ...nodes[0] }, { arc, beginPath: vi.fn() }, 1);
    expect(arc).not.toHaveBeenCalled();
  });

  it("emphasizes a hovered node after 120ms and keeps it 250ms after the pointer loses it", async () => {
    await mount({ graph: extra });
    vi.useFakeTimers();
    mouse("pointerMove");
    hoverNode(0);
    wait(119);
    expect(linkWidth()).toBe(0.6);
    wait(1);
    expect(linkWidth()).toBe(2);
    expect([painted(0).alpha, painted(1).alpha, painted(2).alpha]).toEqual([1, 1, 0.25]);
    expect(painted(0).strokes).toBe(1);
    const before = colorings();
    hoverNode(null);
    wait(200);
    hoverNode(0);
    wait(500);
    expect(colorings()).toBe(before);
    hoverNode(null);
    wait(250);
    expect(linkWidth()).toBe(0.6);
    expect(painted(2).alpha).toBe(1);
    expect(calls("graphData")).toHaveLength(1);
    expect(fake.state.news).toBe(1);
  });

  it("clears the hover when the pointer leaves and restores it on the same node", async () => {
    await mount();
    vi.useFakeTimers();
    mouse("pointerMove");
    hoverNode(0);
    wait(120);
    mouse("pointerLeave");
    expect(linkWidth()).toBe(0.6);
    mouse("pointerMove");
    wait(120);
    expect(linkWidth()).toBe(2);
    mouse("pointerLeave");
    hoverNode(1);
    wait(500);
    expect(linkWidth()).toBe(0.6);
  });

  it("ignores touch hover and hover during a drag", async () => {
    await mount();
    vi.useFakeTimers();
    mouse("pointerDown", "touch");
    hoverNode(0);
    wait(500);
    expect(linkWidth()).toBe(0.6);
    hoverNode(null);
    mouse("pointerMove");
    act(() => last<() => void>("onNodeDrag")());
    hoverNode(1);
    wait(500);
    expect(linkWidth()).toBe(0.6);
  });

  it("drops the emphasis when the emphasized node is filtered out, and restores a selection with it", async () => {
    const { rerender } = await mount({ highlight: "n:b2" });
    expect(linkWidth()).toBe(2);
    rerender(<GraphCanvas {...props({ highlight: "n:b2", graph: { nodes: [nodes[0]!], links: [] } })} />);
    expect(painted(0).alpha).toBe(1);
    expect(linkWidth()).toBe(0.6);
    rerender(<GraphCanvas {...props({ highlight: "n:b2", graph: { ...graph } })} />);
    expect(linkWidth()).toBe(2);
  });

  it("paints labels at a fixed screen size, where the graph transform puts them, at DPR 1 and 2", async () => {
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 20000 });
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 20000 });
    try {
      await mount();
      const node = data()[0]!;
      data().forEach((n, i) => Object.assign(n, { x: 30 + i * 500, y: 70 }));
      for (const dpr of [1, 2]) {
        for (const k of [0.8, 2.5]) {
          const graphTransform = { a: dpr * k, d: dpr * k, e: dpr * 13, f: dpr * 29 };
          let m = graphTransform;
          const painted: { font: string; lineWidth: number; x: number; y: number }[] = [];
          const ctx = {
            font: "", lineWidth: 0, save: vi.fn(), restore: vi.fn(), measureText: () => ({ width: 40 }), strokeText: vi.fn(),
            getTransform: () => graphTransform,
            setTransform: (a: number, _b: number, _c: number, d: number, e: number, f: number) => void (m = { a, d, e, f }),
            fillText: (_: string, x: number, y: number) => void painted.push({ font: ctx.font, lineWidth: ctx.lineWidth, x: m.a * x + m.e, y: m.d * y + m.f }),
          };
          last<(c: object, k: number) => void>("onRenderFramePost")(ctx, k);
          expect(painted[0]?.font).toMatch(/^12px /);
          expect(painted[0]?.lineWidth).toBe(3);
          expect(painted[0]?.x).toBeCloseTo(dpr * (k * 30 + 13));
          const radius = starRadius(node.degree ?? 0, k);
          expect(painted[0]?.y).toBeCloseTo(dpr * (k * (70 + radius) + 4 + 29));
        }
      }
    } finally {
      Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
      Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
    }
  });

  it("caps labels at 8 while the layout moves and 40 once it stops", async () => {
    const many: Props["graph"] = {
      nodes: Array.from({ length: 60 }, (_, i) => ({ handle: `n:x${i}`, name: `Page ${i}`, node_type: "Person", degree: 1 })),
      links: [],
    };
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 20000 });
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 20000 });
    try {
      await mount({ graph: many });
      data().forEach((n, i) => Object.assign(n, { x: i * 60, y: 0 }));
      const labelled = () => {
        const ctx = {
          save: vi.fn(), restore: vi.fn(), measureText: () => ({ width: 40 }), strokeText: vi.fn(), fillText: vi.fn(),
          getTransform: () => ({ a: 2, d: 2, e: 0, f: 0 }), setTransform: vi.fn(),
        };
        last<(c: object, k: number) => void>("onRenderFramePost")(ctx, 2);
        return ctx.fillText.mock.calls.length;
      };
      expect(labelled()).toBe(8);
      act(() => last<() => void>("onEngineStop")());
      expect(labelled()).toBe(40);
    } finally {
      Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
      Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
    }
  });

  describe("camera and lifetime", () => {
    beforeEach(() => {
      Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 300 });
      Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 200 });
    });
    afterEach(() => {
      Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
      Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
      Reflect.deleteProperty(document, "hidden");
    });
    const tick = () => act(() => last<() => void>("onEngineTick")());
    const stop = () => act(() => last<() => void>("onEngineStop")());
    const fits = () => calls("zoomToFit").length;

    it("separates the circles left overlapping when the layout stops", async () => {
      await mount();
      const [a, b] = data() as [Placed, Placed];
      Object.assign(a, { x: 0, y: 0 });
      Object.assign(b, { x: 1, y: 0 });
      stop();
      expect(Math.abs(b.x! - a.x!)).toBeGreaterThan(8);
    });

    it("follows the layout until the final fit", async () => {
      await mount();
      tick();
      tick();
      expect(calls("zoomToFit")).toEqual([[0, 24], [0, 24]]);
      stop();
      tick();
      expect(calls("zoomToFit").slice(2)).toEqual([[400, 24]]);
    });

    for (const [title, move] of [
      ["a press", () => fireEvent.pointerDown(group())],
      ["a wheel the canvas stops from bubbling", () => {
        const child = group().appendChild(document.createElement("canvas"));
        child.addEventListener("wheel", (e) => e.stopImmediatePropagation());
        fireEvent.wheel(child);
      }],
      ["a camera key", () => fireEvent.keyDown(group(), { key: "ArrowLeft" })],
      ["a toolbar button", () => fireEvent.click(screen.getByRole("button", { name: "Zoom in" }))],
    ] as const) {
      it(`${title} cancels the pending fit`, async () => {
        await mount();
        act(() => void move());
        tick();
        stop();
        expect(fits()).toBe(0);
      });
    }

    const setTabHidden = (value: boolean) => {
      Object.defineProperty(document, "hidden", { configurable: true, value });
      act(() => void document.dispatchEvent(new Event("visibilitychange")));
    };
    const reheats = () => calls("d3ReheatSimulation").length;

    it("reheats once, before resuming, when a tab hidden mid-settle returns", async () => {
      await mount();
      setTabHidden(true);
      expect(fake.state.calls.at(-1)?.[0]).toBe("pauseAnimation");
      fake.state.calls.length = 0;
      setTabHidden(false);
      expect(fake.state.calls.map(([n]) => n)).toEqual(["d3ReheatSimulation", "resumeAnimation"]);
      setTabHidden(false);
      expect(reheats()).toBe(1);
    });

    it("does not reheat a settled layout", async () => {
      await mount();
      stop();
      setTabHidden(true);
      setTabHidden(false);
      expect(reheats()).toBe(0);
    });

    it("never reheats under reduced motion", async () => {
      stubMedia({ [REDUCED]: true });
      await mount();
      setTabHidden(true);
      setTabHidden(false);
      expect(reheats()).toBe(0);
    });

    it("warms up once, then seeds later nodes without moving placed ones", async () => {
      stubMedia({ [REDUCED]: true });
      const { rerender } = await mount();
      expect(calls("warmupTicks")).toEqual([[135]]);
      data().forEach((n, i) => Object.assign(n, { x: i * 10, y: 5 }));
      rerender(<GraphCanvas {...props({ graph: extra })} />);
      expect(last("warmupTicks")).toBe(0);
      expect(data().map((n) => [n.x, n.y]).slice(0, 2)).toEqual([[0, 5], [10, 5]]);
      expect(Number.isFinite(data()[2]!.x) && Number.isFinite(data()[2]!.y)).toBe(true);
    });

    it("keeps warming up the local map under reduced motion", async () => {
      stubMedia({ [REDUCED]: true });
      const { rerender } = await mount({ center: "n:a1" });
      data().forEach((n) => Object.assign(n, { x: 1, y: 1 }));
      rerender(<GraphCanvas {...props({ center: "n:a1", graph: { ...graph } })} />);
      expect(last("warmupTicks")).toBe(135);
    });

    it("reveal focuses the map and centers, again for a new object", async () => {
      const positions = new Map([["n:b2", { x: 7, y: 9 }]]);
      const { rerender } = await mount({ positions, reveal: null });
      const moves = () => calls("centerAt").filter((a) => a.length === 3);
      const reveal = { handle: "n:b2" };
      rerender(<GraphCanvas {...props({ positions, reveal })} />);
      expect(group()).toHaveFocus();
      expect(moves()).toEqual([[7, 9, 160]]);
      rerender(<GraphCanvas {...props({ positions, reveal })} />);
      expect(moves()).toHaveLength(1);
      rerender(<GraphCanvas {...props({ positions, reveal: { handle: "n:b2" } })} />);
      expect(moves()).toHaveLength(2);
      tick();
      stop();
      expect(fits()).toBe(0);
      expect(calls("zoom").filter((a) => a.length > 0)).toHaveLength(0);
    });

    it("centers a node that is placed only on a later tick", async () => {
      const { rerender } = await mount();
      rerender(<GraphCanvas {...props({ reveal: { handle: "n:a1" } })} />);
      expect(calls("centerAt").filter((a) => a.length === 3)).toHaveLength(0);
      Object.assign(data()[0]!, { x: 3, y: 4 });
      tick();
      expect(calls("centerAt").filter((a) => a.length === 3)).toEqual([[3, 4, 160]]);
    });
  });

  for (const center of [undefined, "n:a1"]) {
    it(`turns node drag off for a coarse pointer (${center ? "local" : "global"})`, async () => {
      stubMedia({ "(pointer: coarse)": true });
      await mount({ center });
      expect(last("enableNodeDrag")).toBe(false);
      act(() => listeners["(pointer: coarse)"]?.forEach((l) => l({ matches: false })));
      expect(last("enableNodeDrag")).toBe(true);
    });
  }

  it("widens the hit area to 12 screen px for a coarse pointer", async () => {
    const radius = async () => {
      const view = await mount();
      const arc = vi.fn();
      last<(n: object, c: string, ctx: object, k: number) => void>("nodePointerAreaPaint")({ ...nodes[1], x: 0, y: 0 }, "red", { arc, beginPath: vi.fn(), fill: vi.fn() }, 0.05);
      view.unmount();
      return (arc.mock.calls[0]![2] as number) * 0.05;
    };
    expect(await radius()).toBeCloseTo(6);
    stubMedia({ "(pointer: coarse)": true });
    expect(await radius()).toBeCloseTo(12);
  });

  describe("Focus", () => {
    let engineStop: () => void;
    const stop = () => act(() => engineStop());
    const data = () => (calls("graphData").filter((a) => a.length).at(-1)![0] as { nodes: (GraphNode & { x?: number; y?: number })[] }).nodes;
    const subset = () => ({ nodes: nodes.slice(0, 1), links: [] });
    const size = (w: number, h: number) => {
      Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => w });
      Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => h });
    };
    afterEach(() => {
      Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
      Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
    });
    const settledMap = async () => {
      size(800, 600);
      const view = await mount();
      engineStop = last<() => void>("onEngineStop");
      data().forEach((n, i) => Object.assign(n, { x: 100 * i, y: 5 }));
      stop();
      return view;
    };

    it("holds the settled layout, caps the fit and puts everything back", async () => {
      const { rerender } = await settledMap();
      const fits = calls("zoomToFit").length;
      rerender(<GraphCanvas {...props({ graph: subset(), focus: "n:a1" })} />);
      expect(last("d3AlphaDecay")).toBe(1);
      expect(last("cooldownTicks")).toBe(1);
      expect(last("warmupTicks")).toBe(0);
      expect(last("enableNodeDrag")).toBe(false);
      expect(calls("d3Force").at(-1)).toEqual(["center", null]);
      stop();
      expect(calls("zoom").at(-1)).toEqual([3, 400]);
      expect(calls("centerAt").at(-1)).toEqual([5, 30, 400]);
      expect(calls("zoomToFit")).toHaveLength(fits);
      data()[0]!.x = 99;
      rerender(<GraphCanvas {...props({ graph: { ...graph } })} />);
      expect(data().map((n) => n.x)).toEqual([0, 100]);
      expect(calls("zoom").at(-1)).toEqual([1, 400]);
      expect(calls("centerAt").at(-1)).toEqual([0, 0, 400]);
      stop();
      expect(last("d3AlphaDecay")).toBe(0.0228);
      expect(last("cooldownTicks")).toBe(300);
      expect(last("enableNodeDrag")).toBe(true);
      expect(calls("d3Force").at(-1)?.[1]).not.toBeNull();
    });

    it("runs a normal layout when entered before the first one finished", async () => {
      const { rerender } = await mount();
      rerender(<GraphCanvas {...props({ graph: subset(), focus: "n:a1" })} />);
      expect(last("d3AlphaDecay")).toBe(0.0228);
      expect(last("cooldownTicks")).toBe(300);
      expect(last("enableNodeDrag")).toBe(false);
    });

    it("centers a pick again once a moving layout stops, unless the reader takes the camera", async () => {
      const { rerender, container } = await mount();
      engineStop = last<() => void>("onEngineStop");
      Object.assign(data()[0]!, { x: 7, y: 8 });
      const picks = () => calls("centerAt").filter((a) => a.length === 3);
      rerender(<GraphCanvas {...props({ reveal: { handle: "n:a1" } })} />);
      Object.assign(data()[0]!, { x: 9 });
      stop();
      expect(picks()).toEqual([[7, 8, 160], [9, 8, 160]]);
      stop();
      rerender(<GraphCanvas {...props({ graph: { ...graph }, reveal: { handle: "n:a1" } })} />);
      rerender(<GraphCanvas {...props({ graph: { ...graph }, reveal: { handle: "n:a1" } })} />);
      const made = picks().length;
      fireEvent.wheel(container.querySelector(".graph-stage")!);
      stop();
      expect(picks()).toHaveLength(made);
    });
  });

  describe("path", () => {
    const route = ["n:a", "n:b", "n:c", "n:d"];
    const pages: Props["graph"] = {
      nodes: [...route, "n:e"].map((handle) => ({ handle, name: handle, node_type: "Person", degree: 1 })),
      links: [["n:b", "n:a"], ["n:b", "n:c"], ["n:c", "n:d"], ["n:d", "n:e"]].map(([source, target]) => ({ source: source!, target: target! })),
    };
    const widths = () => pages.links.map((l) => last<(l: object) => number>("linkWidth")(l));
    const lit = () => widths().filter((w) => w === 2).length;
    const wait = (ms: number) => act(() => void vi.advanceTimersByTime(ms));
    const stop = () => act(() => last<() => void>("onEngineStop")());
    const framings = () => calls("getGraphBbox");
    const placeAll = () => (last<{ nodes: { x?: number; y?: number }[] }>("graphData").nodes).forEach((n, i) => Object.assign(n, { x: i * 10, y: 0 }));
    /** No step is left to paint. */
    const expectStill = () => {
      const painted = calls("linkWidth").length;
      wait(3000);
      expect(calls("linkWidth")).toHaveLength(painted);
    };
    const show = async (over: Partial<Props> = {}) => {
      const view = await mount({ graph: pages, ...over });
      placeAll();
      stop();
      const pick = (next: Partial<Props>) => view.rerender(<GraphCanvas {...props({ graph: pages, ...over, ...next })} />);
      return { ...view, pick };
    };

    it("lights the lines one by one from the start, without new data", async () => {
      const { pick } = await show();
      vi.useFakeTimers();
      pick({ route, routeFor: {} });
      expect(widths()).toEqual([0.6, 0.6, 0.6, 0.6]);
      wait(239);
      expect(lit()).toBe(0);
      wait(1);
      expect(widths()).toEqual([2, 0.6, 0.6, 0.6]);
      wait(240);
      expect(widths()).toEqual([2, 2, 0.6, 0.6]);
      wait(240);
      expect(widths()).toEqual([2, 2, 2, 0.6]);
      expectStill();
      expect(calls("graphData").filter((a) => a.length)).toHaveLength(1);
    });

    it("finishes a long path within 1.5 seconds", async () => {
      const long = Array.from({ length: 31 }, (_, i) => `n:${i}`);
      const graph: Props["graph"] = {
        nodes: long.map((handle) => ({ handle, name: handle, node_type: "Person", degree: 2 })),
        links: long.slice(1).map((target, i) => ({ source: long[i]!, target })),
      };
      const { pick } = await show({ graph });
      vi.useFakeTimers();
      pick({ route: long, routeFor: {} });
      wait(1500);
      expect(graph.links.every((l) => last<(l: object) => number>("linkWidth")(l) === 2)).toBe(true);
      expectStill();
    });

    it("lights all at once under reduced motion, also when it changes halfway", async () => {
      const { pick } = await show();
      vi.useFakeTimers();
      pick({ route, routeFor: {} });
      wait(240);
      act(() => listeners[REDUCED]?.forEach((l) => l({ matches: true })));
      expect(lit()).toBe(3);
      expectStill();
      pick({ route: [...route], routeFor: {} });
      expect(lit()).toBe(3);
      expectStill();
    });

    it("shows a route changed by a filter at once and leaves the camera", async () => {
      const { pick } = await show();
      vi.useFakeTimers();
      const routeFor = {};
      pick({ route, routeFor });
      const framed = framings().length;
      pick({ route: route.slice(1), routeFor });
      expect(lit()).toBe(2);
      expect(framings()).toHaveLength(framed);
      expectStill();
    });

    it("does not animate or frame a path that a filter brings back after a choice without one", async () => {
      const { pick } = await show();
      vi.useFakeTimers();
      const routeFor = {};
      pick({ routeFor });
      pick({ route, routeFor });
      expect(lit()).toBe(3);
      expect(framings()).toHaveLength(0);
    });

    it("leaves no timer behind on unmount", async () => {
      const { pick, unmount } = await show();
      vi.useFakeTimers();
      pick({ route, routeFor: {} });
      unmount();
      expectStill();
    });

    it("keeps the path lit and ringed through hover, and returns the map when it goes", async () => {
      const { pick } = await show({ highlight: "n:e" });
      vi.useFakeTimers();
      const routeFor = {};
      pick({ route, routeFor });
      wait(1500);
      const painted = calls("linkWidth").length;
      fireEvent.pointerMove(group(), { pointerType: "mouse" });
      act(() => last<(n: object) => void>("onNodeHover")({ handle: "n:b" }));
      wait(500);
      expect(calls("linkWidth")).toHaveLength(painted);
      expect(widths()).toEqual([2, 2, 2, 0.6]);
      const ring = (handle: string) => {
        const ctx = { beginPath: vi.fn(), arc: vi.fn(), fill: vi.fn(() => void (alpha = ctx.globalAlpha)), stroke: vi.fn(), globalAlpha: 1 };
        let alpha = 0;
        last<(n: object, c: object, k: number) => void>("nodeCanvasObject")({ x: 0, y: 0, handle, name: handle, node_type: "Person", degree: 1 }, ctx, 1);
        return [alpha, ctx.stroke.mock.calls.length];
      };
      // End, middle and the selected page off the path.
      expect([ring("n:a"), ring("n:b"), ring("n:d"), ring("n:e")]).toEqual([[1, 1], [1, 0], [1, 1], [1, 1]]);
      pick({ route, routeFor, highlight: undefined });
      expect(ring("n:e")).toEqual([0.25, 0]);
      pick({ highlight: undefined });
      // The hover that the path outranked takes over again.
      expect(ring("n:b")).toEqual([1, 1]);
      expect(widths()).toEqual([2, 2, 0.6, 0.6]);
    });

    it("frames the path pages, and again when a moving layout stops unless the reader takes the camera", async () => {
      Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 800 });
      Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 600 });
      onTestFinished(() => {
        Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
        Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
      });
      for (const wheel of [false, true]) {
        const view = await mount({ graph: pages });
        placeAll();
        view.rerender(<GraphCanvas {...props({ graph: pages, route, routeFor: {} })} />);
        const filter = framings()[0]![0] as (n: { handle: string }) => boolean;
        expect([filter({ handle: "n:a" }), filter({ handle: "n:e" })]).toEqual([true, false]);
        if (wheel) fireEvent.wheel(view.container.querySelector(".graph-stage")!);
        stop();
        stop();
        expect(framings()).toHaveLength(wheel ? 1 : 2);
        expect(calls("zoom").filter((a) => a.length > 0).at(-1)).toEqual([3, 400]);
        view.unmount();
        fake.state.calls.length = 0;
      }
    });

    it("frames once the pages have positions", async () => {
      const view = await mount({ graph: pages });
      view.rerender(<GraphCanvas {...props({ graph: pages, route, routeFor: {} })} />);
      expect(framings()).toHaveLength(0);
      placeAll();
      stop();
      expect(framings()).toHaveLength(1);
    });
  });
});
