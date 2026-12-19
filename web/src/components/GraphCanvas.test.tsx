import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { GraphNode, GraphResponse } from "../types/api";
import { GraphCanvas } from "./GraphCanvas";

type Call = [string, unknown[]];
const fake = vi.hoisted(() => {
  const state = { calls: [] as Call[], throwOnNew: false, news: 0 };
  const make = () => {
    const proxy: object = new Proxy({}, {
      get: (_t, name) => {
        if (typeof name === "symbol" || name === "then") return undefined;
        return (...args: unknown[]) => {
          state.calls.push([name, args]);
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
const DARK = "(prefers-color-scheme: dark)";

const nodes: GraphNode[] = [
  { handle: "n:a1", name: "Marta Vega", node_type: "Person", degree: 2 },
  { handle: "n:b2", name: "Clay Studio", node_type: "Place", degree: 1 },
];
const graph: Pick<GraphResponse, "nodes" | "links"> = { nodes, links: [{ source: "n:a1", target: "n:b2" }] };

async function mount(over: Partial<Parameters<typeof GraphCanvas>[0]> = {}) {
  const view = render(<GraphCanvas graph={graph} onOpen={() => {}} {...over} />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Fit to view" })).toBeEnabled());
  return view;
}

beforeEach(() => {
  fake.state.calls.length = 0;
  fake.state.throwOnNew = false;
  fake.state.news = 0;
  stubMedia({});
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

describe("GraphCanvas", () => {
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

  it("opens a node on click", async () => {
    const onOpen = vi.fn();
    await mount({ onOpen });
    last<(n: GraphNode) => void>("onNodeClick")(nodes[0]!);
    expect(onOpen).toHaveBeenCalledWith("n:a1");
  });

  it("strokes the ring in light mode only", async () => {
    await mount();
    const stroke = vi.fn();
    const ctx = { beginPath: vi.fn(), arc: vi.fn(), stroke, lineWidth: 0, strokeStyle: "" };
    last<(n: object, c: object, s: number) => void>("nodeCanvasObject")({ ...nodes[0], x: 1, y: 2 }, ctx, 2);
    expect(stroke).toHaveBeenCalledOnce();
    expect(ctx.lineWidth).toBe(0.5);
  });

  it("skips the ring in dark mode", async () => {
    stubMedia({ [DARK]: true });
    await mount();
    const stroke = vi.fn();
    last<(n: object, c: object, s: number) => void>("nodeCanvasObject")({ ...nodes[0] }, { stroke, beginPath: vi.fn(), arc: vi.fn() }, 1);
    expect(stroke).not.toHaveBeenCalled();
  });

  it("keeps node objects across rerenders and skips graphData for the same graph", async () => {
    const { rerender } = await mount();
    const first = (last<{ nodes: object[] }>("graphData")).nodes[0];
    rerender(<GraphCanvas graph={graph} onOpen={() => {}} />);
    expect(calls("graphData")).toHaveLength(1);
    rerender(<GraphCanvas graph={{ ...graph }} onOpen={() => {}} />);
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
    render(<GraphCanvas graph={graph} onOpen={() => {}} />);
    expect(await screen.findByText("Could not load the graph view.")).toBeInTheDocument();
    fake.state.throwOnNew = false;
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Fit to view" })).toBeEnabled());
    expect(screen.queryByText("Could not load the graph view.")).not.toBeInTheDocument();
  });

  it("labels the canvas with counts and fits on demand", async () => {
    await mount();
    expect(screen.getByRole("img")).toHaveAccessibleName(/Graph of 2 entities and 1 link\./);
    await userEvent.click(screen.getByRole("button", { name: "Fit to view" }));
    expect(calls("zoomToFit").at(-1)).toEqual([400, 24]);
  });
});
