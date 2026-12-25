import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "../api/client";
import { createApp } from "../router";
import type { CardEdge, NodeDetail } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn(), login: vi.fn(), logout: vi.fn() }));
type Graph = { nodes: { handle: string }[]; links: { source: string; target: string }[] };
const fake = vi.hoisted(() => {
  const state = { graphData: [] as unknown[], onNodeClick: undefined as undefined | ((n: { handle: string }) => void) };
  const proxy: object = new Proxy({}, {
    get: (_t, name) => {
      if (typeof name === "symbol" || name === "then") return undefined;
      return (...args: unknown[]) => {
        if (name === "onNodeClick") state.onNodeClick = args[0] as typeof state.onNodeClick;
        if (name === "graphData") state.graphData.push(args[0]);
        if (args.length === 0 && name === "zoom") return 1;
        if (args.length === 0 && name === "centerAt") return { x: 0, y: 0 };
        return proxy;
      };
    },
  });
  return { state, proxy };
});
vi.mock("force-graph", () => ({ default: function ForceGraph() { return fake.proxy; } }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: api.login, logout: api.logout }));

const edge = (handle: string, name: string): CardEdge =>
  ({ dir: "out", edge_type: "friend_of", other_handle: handle, other_name: name, other_type: "Person", note: null });
const ALDER = edge("n:abc123", "Alder");
const BEA = edge("n:bea777", "Bea");
const CED = edge("n:ced888", "Ced");
const DOV = edge("n:dev444", "Dov");

const page = (of: CardEdge, summary: string, links: CardEdge[], over: Partial<NodeDetail> = {}): NodeDetail =>
  ({ handle: of.other_handle, name: of.other_name, node_type: "Person", summary, aliases: [], redirected_from: null, links, ...over });

type Answer = NodeDetail | Error | Promise<NodeDetail>;
let pages: Record<string, Answer>;
let signedIn: boolean;

const list = <T,>(items: T[]) => ({ items, total: items.length, next: null, prev: null });
const dovRow = { handle: "n:dev444", name: "Dov", node_type: "Person", aliases: [], summary: null };

function answer(path: string): Promise<unknown> {
  if (path.startsWith("/api/search/facets")) return Promise.resolve({ clients: [], langs: [] });
  if (path.startsWith("/api/suggest"))
    return Promise.resolve({ pages: [{ handle: "n:dev444", name: "Dov", node_type: "Person", alias: null }] });
  if (path.startsWith("/api/search")) return Promise.resolve({ nodes: [dovRow], docs: [], beyond_caps: 0, semantic: "on" });
  if (path.startsWith("/api/library")) return Promise.resolve(list([dovRow]));
  if (path.includes("/documents")) return Promise.resolve(list([]));
  if (path.includes("/history")) return Promise.resolve({ items: [], next: null });
  const found = pages[path.split("/").at(-1) ?? ""];
  if (found === undefined) return Promise.reject(new ApiError(404, null));
  return found instanceof Error ? Promise.reject(found) : Promise.resolve(found);
}

beforeEach(() => {
  vi.resetAllMocks();
  sessionStorage.clear();
  fake.state.graphData.length = 0;
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  signedIn = true;
  api.getSession.mockImplementation(() =>
    signedIn ? Promise.resolve({ expires_in_secs: 100 }) : Promise.reject(new UnauthorizedError(null)),
  );
  api.logout.mockImplementation(async () => { signedIn = false; });
  api.login.mockImplementation(async () => { signedIn = true; });
  api.apiFetch.mockImplementation(answer);
  pages = {
    abc123: page(ALDER, "Alder met Bea and Ced at the kiln.", [BEA, CED, DOV]),
    bea777: page(BEA, "Bea knows Ced.", [CED, ALDER]),
    ced888: page(CED, "Quiet by the shed.", [ALDER, DOV]),
    dev444: page(DOV, "Keeps bees.", [CED]),
  };
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function mount(path = "/nodes/abc123") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

function timedUser() {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  return userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
}
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

const searchField = () => screen.getByRole("combobox", { name: "Search pages and memories" });
const heading = (name: string) => screen.findByRole("heading", { level: 1, name });
const trail = () => screen.queryByRole("navigation", { name: "Memory trail" });
const steps = () => {
  const nav = trail();
  return nav ? within(nav).getAllByRole("listitem").map((li) => li.textContent) : [];
};
const summary = () => document.querySelector(".article-summary") as HTMLElement;
const connections = () => within(screen.getByRole("region", { name: "Connections" }));
// jsdom treats a popover as closed (no showPopover), so role queries must include hidden.
const cards = () => screen.queryAllByRole("tooltip", { hidden: true });
const card = () => cards()[0] ?? null;
const graph = () => fake.state.graphData.at(-1) as Graph | undefined;
const mapOf = (handle: string) => waitFor(() => expect(graph()?.nodes[0]?.handle).toBe(handle));
const callsFor = (key: string) =>
  api.apiFetch.mock.calls.filter(([p]) => String(p) === `/api/nodes/${key}`).length;

/** Alder, then Bea by the summary link, then Ced by the canvas. */
async function threeSteps(user: ReturnType<typeof userEvent.setup> = userEvent.setup()) {
  await heading("Alder");
  await user.click(within(summary()).getByRole("link", { name: "Bea" }));
  await heading("Bea");
  await mapOf("n:bea777");
  await act(async () => fake.state.onNodeClick?.({ handle: "n:ced888" }));
  await heading("Ced");
  await mapOf("n:ced888");
}

describe("Memory Trail", () => {
  it("extends by text and graph, shortens by the trail, and invents no links", async () => {
    mount();
    await threeSteps();
    expect(steps()).toEqual(["Alder", "Bea", "Ced"]);
    expect(graph()?.links).toEqual(["n:abc123", "n:dev444"].map((target) => ({ source: "n:ced888", target })));
    await userEvent.click(within(trail() as HTMLElement).getByRole("link", { name: "Alder" }));
    await heading("Alder");
    expect(trail()).toBeNull();
  });

  it("collapses a loop, and Back and Forward restore every entry without requests", async () => {
    const app = mount();
    await threeSteps();
    await userEvent.click(connections().getByRole("link", { name: "Alder" }));
    await heading("Alder");
    expect(trail()).toBeNull();
    const before = api.apiFetch.mock.calls.length;
    const visit = async (move: "back" | "forward", name: string, expected: string[]) => {
      act(() => app.router.history[move]());
      await heading(name);
      await waitFor(() => expect(steps()).toEqual(expected));
    };
    await visit("back", "Ced", ["Alder", "Bea", "Ced"]);
    await visit("back", "Bea", ["Alder", "Bea"]);
    await visit("back", "Alder", []);
    await visit("forward", "Bea", ["Alder", "Bea"]);
    await visit("forward", "Ced", ["Alder", "Bea", "Ced"]);
    await visit("forward", "Alder", []);
    expect(api.apiFetch.mock.calls.length).toBe(before);
  });

  it("starts fresh after a search, the Index or home, and Back from home restores it", async () => {
    const app = mount();
    await threeSteps();
    await userEvent.click(screen.getByRole("link", { name: "Hippocampus home" }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/"));
    expect(trail()).toBeNull();
    act(() => app.router.history.back());
    await heading("Ced");
    await waitFor(() => expect(steps()).toEqual(["Alder", "Bea", "Ced"]));

    await userEvent.type(searchField(), "dov{Enter}");
    await userEvent.click(await within(await screen.findByRole("main")).findByRole("link", { name: /Dov/ }));
    await heading("Dov");
    expect(trail()).toBeNull();

    await userEvent.click(connections().getByRole("link", { name: "Ced" }));
    await heading("Ced");
    expect(steps()).toEqual(["Dov", "Ced"]);
    await userEvent.click(screen.getByRole("link", { name: "Index" }));
    await userEvent.click(await within(await screen.findByRole("main")).findByRole("link", { name: "Dov" }));
    await heading("Dov");
    expect(trail()).toBeNull();

    await userEvent.click(screen.getByRole("link", { name: "Hippocampus home" }));
    await userEvent.click(screen.getByRole("link", { name: "Index" }));
    await userEvent.click(await within(await screen.findByRole("main")).findByRole("link", { name: "Dov" }));
    await heading("Dov");
    expect(trail()).toBeNull();
  });

  it("starts fresh after choosing a suggestion", async () => {
    mount();
    await threeSteps();
    await userEvent.type(searchField(), "do");
    await userEvent.click(await screen.findByRole("option", { name: /Dov/ }));
    await heading("Dov");
    expect(trail()).toBeNull();
    expect(searchField()).toHaveValue("");
  });

  it("shows no trail on entries from before a new sign-in", async () => {
    const app = mount();
    await heading("Alder");
    await userEvent.click(within(summary()).getByRole("link", { name: "Bea" }));
    await heading("Bea");
    expect(steps()).toEqual(["Alder", "Bea"]);
    await userEvent.click(screen.getByRole("button", { name: "Sign out", hidden: true }));
    await userEvent.type(await screen.findByLabelText("Admin password"), "invented");
    await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/"));
    act(() => app.router.history.go(-2));
    await heading("Bea");
    expect(trail()).toBeNull();
  });

  it("keeps the trail through a merge redirect and never shows the loser name", async () => {
    pages.abc123 = page(ALDER, "Alder once met Abe.", [edge("n:aaa999", "Abe")]);
    pages.aaa999 = page(CED, "Quiet by the shed.", [ALDER], { redirected_from: "n:aaa999" });
    const app = mount();
    await heading("Alder");
    await userEvent.click(within(summary()).getByRole("link", { name: "Abe" }));
    await heading("Ced");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/nodes/ced888"));
    await waitFor(() => expect(steps()).toEqual(["Alder", "Ced"]));
    expect(screen.queryByText(/Abe/)).toBeNull();
    expect(app.router.history.length).toBe(2);
  });
});

describe("link previews", () => {
  it("shows one card across mouse, keyboard and touch, and a tap only navigates", async () => {
    const user = timedUser();
    mount();
    await heading("Alder");
    await user.hover(within(summary()).getByRole("link", { name: "Bea" }));
    await wait(300);
    expect(cards()).toHaveLength(1);
    expect(card()).toHaveTextContent("Bea");
    act(() => screen.getByRole("heading", { level: 1 }).focus());
    await user.tab();
    await user.tab();
    await wait(300);
    expect(cards()).toHaveLength(1);
    await waitFor(() => expect(card()).toHaveTextContent("Quiet by the shed."));
    expect(callsFor("dev444")).toBe(0);
    await user.pointer({ keys: "[TouchA]", target: connections().getByRole("link", { name: "Dov" }) });
    await heading("Dov");
    expect(card()).toBeNull();
    expect(callsFor("dev444")).toBe(1);
  });

  it("reports a failed preview and still follows the link", async () => {
    pages.bea777 = new ApiError(500, null);
    const user = timedUser();
    mount();
    await heading("Alder");
    const link = within(summary()).getByRole("link", { name: "Bea" });
    await user.hover(link);
    await wait(300);
    expect(await screen.findByText("Preview unavailable. The link still works.")).toBeInTheDocument();
    await wait(2000);
    expect(callsFor("bea777")).toBe(1);
    await user.click(link);
    await wait(1100);
    expect(await screen.findByText("Could not load this entity.")).toBeInTheDocument();
    expect(card()).toBeNull();
    expect(callsFor("bea777")).toBe(3);
  });

  it("opens the article normally after a failed preview", async () => {
    const bea = pages.bea777 as NodeDetail;
    pages.bea777 = new ApiError(500, null);
    const user = timedUser();
    mount();
    await heading("Alder");
    const link = within(summary()).getByRole("link", { name: "Bea" });
    await user.hover(link);
    await wait(300);
    expect(await screen.findByText("Preview unavailable. The link still works.")).toBeInTheDocument();
    pages.bea777 = bea;
    await user.click(link);
    await heading("Bea");
    expect(callsFor("bea777")).toBe(2);
  });

  it("navigates at once while the preview is loading", async () => {
    let release: (n: NodeDetail) => void = () => {};
    const bea = pages.bea777 as NodeDetail;
    pages.bea777 = new Promise<NodeDetail>((r) => { release = r; });
    const user = timedUser();
    mount();
    await heading("Alder");
    const link = within(summary()).getByRole("link", { name: "Bea" });
    await user.hover(link);
    await wait(300);
    expect(card()).toHaveTextContent("Loading summary…");
    await user.click(link);
    expect(await screen.findByRole("status", { name: "Loading entity" })).toBeInTheDocument();
    expect(card()).toBeNull();
    expect(callsFor("bea777")).toBe(1);
    release(bea);
    await heading("Bea");
    expect(callsFor("bea777")).toBe(1);
  });
});

describe("removed records", () => {
  const gone = () => new ApiError(410, { error: "forgotten" });
  const live = () => document.querySelector("main [aria-live='polite'].visually-hidden");

  it("drops the link, sentence, canvas node, trail step and card, then stays gone", async () => {
    const user = timedUser();
    const app = mount();
    await threeSteps(user);
    await wait(31_000);
    pages.abc123 = gone();
    act(() => connections().getByRole("link", { name: "Alder" }).focus());
    await wait(300);
    await waitFor(() => expect(screen.queryAllByText(/Alder/)).toEqual([]));
    expect(card()).toBeNull();
    expect(steps()).toEqual(["Bea", "Ced"]);
    await waitFor(() => expect(graph()?.nodes.map((n) => n.handle)).toEqual(["n:ced888", "n:dev444"]));
    expect(live()).toHaveTextContent("A linked page was forgotten. Its link was removed.");
    await waitFor(() => expect(screen.getByRole("heading", { level: 1, name: "Ced" })).toHaveFocus());

    act(() => app.router.history.back());
    await heading("Bea");
    expect(screen.queryAllByText(/Alder/)).toEqual([]);
    expect(trail()).toBeNull();
    // Leave the article so nothing observes the registry, then outlive the default gcTime.
    await user.click(screen.getByRole("link", { name: "Hippocampus home" }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/"));
    await wait(360_000);
    act(() => app.router.history.back());
    await heading("Bea");
    await mapOf("n:bea777");
    expect(screen.queryAllByText(/Alder/)).toEqual([]);
    expect(trail()).toBeNull();
  });

  it.each([
    ["keeps a surviving expanded map and focuses its close button", [BEA, CED]],
    ["releases the page when the expanded map loses its last link", [BEA]],
  ])("%s", async (_, links) => {
    pages.abc123 = page(ALDER, "Alder met Bea.", links);
    pages.bea777 = gone();
    const user = timedUser();
    mount();
    await heading("Alder");
    await mapOf("n:abc123");
    await user.click(screen.getByRole("button", { name: "Expand map" }));
    const expandedList = document.querySelector(".local-map-list") as HTMLElement;
    act(() => within(expandedList).getByRole("link", { name: "Bea" }).focus());
    await wait(300);
    await waitFor(() => expect(screen.queryAllByRole("link", { name: "Bea" })).toEqual([]));
    if (links.length > 1) {
      await waitFor(() => expect(screen.getByRole("button", { name: "Close expanded map" })).toHaveFocus());
    } else {
      expect(screen.queryByRole("complementary")).toBeNull();
      expect(document.querySelectorAll("[inert]")).toHaveLength(0);
      await waitFor(() => expect(screen.getByRole("heading", { level: 1 })).toHaveFocus());
    }
  });

  it("does not pass focus to the next summary link when the focused one is removed", async () => {
    pages.bea777 = gone();
    timedUser();
    mount();
    await heading("Alder");
    act(() => within(summary()).getByRole("link", { name: "Bea" }).focus());
    await wait(300);
    await waitFor(() => expect(screen.queryAllByRole("link", { name: "Bea" })).toEqual([]));
    await waitFor(() => expect(screen.getByRole("heading", { level: 1 })).toHaveFocus());
  });

  it("leaves focus alone when a hover preview finds the record forgotten", async () => {
    pages.bea777 = gone();
    const user = timedUser();
    mount();
    await heading("Alder");
    act(() => searchField().focus());
    await user.hover(within(summary()).getByRole("link", { name: "Bea" }));
    await wait(300);
    await waitFor(() => expect(screen.queryAllByRole("link", { name: "Bea" })).toEqual([]));
    expect(searchField()).toHaveFocus();
  });
});
