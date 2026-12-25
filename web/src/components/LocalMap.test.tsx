import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { useEffect, useState, type ComponentType, type ReactNode } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CardEdge, NodeDetail } from "../types/api";
import { LocalMap } from "./LocalMap";
import { ReferenceContext, useReferences } from "./ReferenceLink";

const fake = vi.hoisted(() => {
  const state = {
    news: 0,
    onNodeClick: undefined as undefined | ((n: { handle: string }) => void),
    linkWidth: undefined as undefined | ((l: { source: string; target: string }) => number),
  };
  const make = () => {
    const proxy: object = new Proxy({}, {
      get: (_t, name) => {
        if (typeof name === "symbol" || name === "then") return undefined;
        return (...args: unknown[]) => {
          if (name === "onNodeClick") state.onNodeClick = args[0] as typeof state.onNodeClick;
          if (name === "linkWidth") state.linkWidth = args[0] as typeof state.linkWidth;
          if (args.length === 0 && name === "zoom") return 1;
          if (args.length === 0 && name === "centerAt") return { x: 0, y: 0 };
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
    fake.state.news += 1;
    return fake.make();
  },
}));

const edge = (over: Partial<CardEdge>): CardEdge => ({
  dir: "out", edge_type: "friend_of", other_handle: "n:bea777", other_name: "Bea", other_type: "Person", note: null, ...over,
});
const alder = (links: CardEdge[], over: Partial<NodeDetail> = {}): NodeDetail => ({
  handle: "n:abc123", name: "Alder", node_type: "Person", summary: null, aliases: [], links, redirected_from: null, ...over,
});
const positions = new Map<string, { x: number; y: number }>();

let setNode: (n: NodeDetail) => void = () => {};

function Page({ initial }: { initial: NodeDetail }) {
  const [node, set] = useState(initial);
  useEffect(() => {
    setNode = set;
  }, [set]);
  return (
    <>
      <header data-testid="header"><a href="/x">Header link</a></header>
      <main data-testid="main">
        <article data-testid="article">Article</article>
        <LocalMap node={node} positions={positions} />
      </main>
    </>
  );
}

type Wrap = ComponentType<{ children: ReactNode }>;

async function mount(node: NodeDetail, Wrap: Wrap = ({ children }) => children) {
  const root = createRootRoute({ component: () => <Wrap><Page initial={node} /></Wrap> });
  const target = createRoute({ getParentRoute: () => root, path: "/nodes/$key" });
  const index = createRoute({ getParentRoute: () => root, path: "/" });
  const router = createRouter({ routeTree: root.addChildren([target, index]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  await router.load();
  const view = render(<RouterProvider router={router} />);
  const swap = async (next: NodeDetail) => {
    await act(async () => setNode(next));
  };
  return { router, view, swap };
}

const two = [edge({}), edge({ other_handle: "n:c3d4e5", other_name: "Ced", dir: "in", edge_type: "works_with" })];

beforeEach(() => {
  fake.state.news = 0;
  fake.state.onNodeClick = undefined;
  fake.state.linkWidth = undefined;
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

describe("LocalMap", () => {
  it("renders nothing and builds no graph without links", async () => {
    await mount(alder([]));
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
    await act(async () => {});
    expect(fake.state.news).toBe(0);
  });

  it("names the group and links the help text", async () => {
    await mount(alder(two));
    const group = await screen.findByRole("group", { name: "Map of Alder and 2 connected pages." });
    expect(screen.getByRole("heading", { level: 2, name: "Nearby pages" })).toBeInTheDocument();
    await waitFor(() => expect(group).toHaveAttribute("aria-describedby"));
    const help = document.getElementById(group.getAttribute("aria-describedby") ?? "");
    expect(help).toHaveTextContent("Select a page to open it.");
    expect(help).not.toHaveTextContent("Escape");
  });

  it("uses the singular for one connected page", async () => {
    await mount(alder([edge({})]));
    expect(await screen.findByRole("group", { name: "Map of Alder and 1 connected page." })).toBeInTheDocument();
  });

  it("opens a neighbor on click and ignores the center", async () => {
    const { router } = await mount(alder(two));
    await waitFor(() => expect(fake.state.onNodeClick).toBeDefined());
    await act(async () => fake.state.onNodeClick?.({ handle: "n:abc123" }));
    expect(router.state.location.pathname).toBe("/");
    await act(async () => fake.state.onNodeClick?.({ handle: "n:bea777" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/nodes/bea777"));
  });

  const trail = { epoch: "e1", steps: [{ handle: "n:abc123", name: "Alder" }] };
  const beaLink = { source: "n:abc123", target: "n:bea777" };
  const fixed: Wrap = ({ children }) => (
    <ReferenceContext.Provider value={{ trail, article: "abc123", active: "n:bea777", shownId: null, previewId: "p", show() {}, hide() {} }}>
      {children}
    </ReferenceContext.Provider>
  );
  const linked = new Set(["n:bea777", "n:c3d4e5"]);
  const Live: Wrap = ({ children }) => {
    const { references } = useReferences("abc123", linked);
    return <ReferenceContext.Provider value={references}>{children}</ReferenceContext.Provider>;
  };

  it("carries the trail on a canvas click and passes the highlight down", async () => {
    const { router } = await mount(alder(two), fixed);
    await waitFor(() => expect(fake.state.linkWidth?.(beaLink)).toBe(2));
    await act(async () => fake.state.onNodeClick?.({ handle: "n:bea777" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/nodes/bea777"));
    expect(router.state.location.state.trail).toEqual(trail);
  });

  it("pushes no trail and highlights nothing without a provider", async () => {
    const { router } = await mount(alder(two));
    await waitFor(() => expect(fake.state.onNodeClick).toBeDefined());
    expect(fake.state.linkWidth?.(beaLink)).toBe(1);
    await act(async () => fake.state.onNodeClick?.({ handle: "n:bea777" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/nodes/bea777"));
    expect(router.state.location.state.trail).toBeUndefined();
  });

  it("lets Escape drop the list highlight first and close the map second", async () => {
    await mount(alder(two), Live);
    fireEvent.click(await screen.findByRole("button", { name: "Expand map" }));
    const link = screen.getByRole("link", { name: "Bea" });
    act(() => link.focus());
    await waitFor(() => expect(fake.state.linkWidth?.(beaLink)).toBe(2));
    fireEvent.keyDown(link, { key: "Escape" });
    expect(fake.state.linkWidth?.(beaLink)).toBe(1);
    expect(screen.getByRole("button", { name: "Close expanded map" })).toBeInTheDocument();
    fireEvent.keyDown(link, { key: "Escape" });
    expect(screen.getByRole("button", { name: "Expand map" })).toBeInTheDocument();
  });

  it("expands into a dialog, makes the rest inert, and Escape restores it", async () => {
    await mount(alder(two));
    const aside = (await screen.findByRole("heading", { name: "Nearby pages" })).closest("aside") as HTMLElement;
    const kept = screen.getByTestId("article");
    kept.setAttribute("inert", "");
    const expand = await screen.findByRole("button", { name: "Expand map" });
    fireEvent.click(expand);
    const close = screen.getByRole("button", { name: "Close expanded map" });
    expect(aside).toHaveAttribute("role", "dialog");
    expect(aside).toHaveAttribute("aria-modal", "true");
    expect(aside).toHaveAttribute("data-expanded");
    expect(close).toHaveFocus();
    expect(screen.getByTestId("header")).toHaveAttribute("inert");
    expect(kept).toHaveAttribute("inert");
    expect(aside).not.toHaveAttribute("inert");
    expect(aside.parentElement).not.toHaveAttribute("inert");
    expect(screen.getByRole("heading", { level: 3, name: "Connections" })).toBeInTheDocument();
    expect(screen.getByText(/Alder friend of/)).toBeInTheDocument();
    expect(document.getElementById(screen.getByRole("group").getAttribute("aria-describedby") ?? "")).toHaveTextContent("Escape closes");

    fireEvent.keyDown(document, { key: "Escape" });
    expect(aside).not.toHaveAttribute("data-expanded");
    expect(screen.getByTestId("header")).not.toHaveAttribute("inert");
    expect(kept).toHaveAttribute("inert");
    expect(document.querySelectorAll("[inert]")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Expand map" })).toHaveFocus();
  });

  it("offers to hide the wiki only while expanded", async () => {
    await mount(alder(two));
    const expand = await screen.findByRole("button", { name: "Expand map" });
    expect(screen.queryByRole("button", { name: "Hide the wiki" })).toBeNull();
    fireEvent.click(expand);
    expect(within(screen.getByRole("dialog")).getByRole("button", { name: "Hide the wiki" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Close expanded map" })).toBe(expand);
  });

  it("ignores a prevented Escape", async () => {
    await mount(alder(two));
    fireEvent.click(await screen.findByRole("button", { name: "Expand map" }));
    const event = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    event.preventDefault();
    document.dispatchEvent(event);
    expect(screen.getByRole("button", { name: "Close expanded map" })).toBeInTheDocument();
  });

  it("collapses and clears inert when the article changes while expanded", async () => {
    const { swap } = await mount(alder(two));
    fireEvent.click(await screen.findByRole("button", { name: "Expand map" }));
    expect(document.querySelectorAll("[inert]").length).toBeGreaterThan(0);
    await swap(alder([edge({ other_handle: "n:alder1", other_name: "Alder" })], { handle: "n:bea777", name: "Bea" }));
    expect(await screen.findByRole("button", { name: "Expand map" })).toBeInTheDocument();
    expect(document.querySelectorAll("[inert]")).toHaveLength(0);
  });

  it("clears inert on unmount while expanded", async () => {
    const { view } = await mount(alder(two));
    fireEvent.click(await screen.findByRole("button", { name: "Expand map" }));
    expect(document.querySelectorAll("[inert]").length).toBeGreaterThan(0);
    view.unmount();
    expect(document.querySelectorAll("[inert]")).toHaveLength(0);
  });
});
