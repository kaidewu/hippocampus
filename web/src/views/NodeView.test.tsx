import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { HistoryPage, LibraryDoc, ListPage, NodeDetail } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
const fake = vi.hoisted(() => {
  const state = {
    news: 0,
    fail: false,
    calls: [] as string[],
    graphData: [] as { nodes: { handle: string; x?: number; y?: number }[] }[],
    onNodeClick: undefined as undefined | ((n: { handle: string }) => void),
  };
  const proxy: object = new Proxy({}, {
    get: (_t, name) => {
      if (typeof name === "symbol" || name === "then") return undefined;
      return (...args: unknown[]) => {
        state.calls.push(name);
        if (name === "onNodeClick") state.onNodeClick = args[0] as typeof state.onNodeClick;
        if (name === "graphData") state.graphData.push(args[0] as (typeof state.graphData)[number]);
        if (args.length === 0 && name === "zoom") return 1;
        if (args.length === 0 && name === "centerAt") return { x: 0, y: 0 };
        return proxy;
      };
    },
  });
  return { state, proxy };
});
vi.mock("force-graph", () => ({
  default: function ForceGraph() {
    fake.state.news += 1;
    if (fake.state.fail) throw new Error("canvas failed");
    return fake.proxy;
  },
}));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const node = (over: Partial<NodeDetail> = {}): NodeDetail => ({
  handle: "n:abc123", name: "Alder", node_type: "Person", summary: "Invented neighbour", aliases: ["alder b."],
  redirected_from: null,
  links: [
    { dir: "out", edge_type: "friend_of", other_handle: "n:bea777", other_name: "Bea", other_type: "Person", note: null },
    { dir: "in", edge_type: "works_with", other_handle: "n:ced888", other_name: "Ced", other_type: "Person", note: "Shared shed" },
  ],
  ...over,
});
const doc = (n: number): LibraryDoc => ({ handle: `d:doc${n}`, date: "2026-03-14", kind: "journal", author: "user", client: "cli", lang: "en", preview: `Preview ${n}` });
const docsPage = (items: LibraryDoc[], next: string | null, total = items.length): ListPage<LibraryDoc> => ({ items, total, next, prev: null });
const at = new Date(2026, 2, 14, 9, 30).getTime();
const histPage = (alias: string, next: string | null): HistoryPage => ({
  items: [{ at, device: "cloud", merged: false, kind: "alias_added", alias }], next,
});

type Handler = (path: string) => unknown;
let routes: { node: Handler; docs: Handler; history: Handler };

function mount(path = "/nodes/abc123") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

beforeEach(() => {
  vi.resetAllMocks();
  Object.assign(fake.state, { news: 0, fail: false, calls: [], graphData: [], onNodeClick: undefined });
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  routes = {
    node: () => Promise.resolve(node()),
    docs: () => Promise.resolve(docsPage([doc(1)], null)),
    history: () => Promise.resolve(histPage("first alias", null)),
  };
  api.apiFetch.mockImplementation((path: string) =>
    path.includes("author=agent") ? Promise.resolve(docsPage([], null)) : path.includes("/documents") ? routes.docs(path) : path.includes("/history") ? routes.history(path) : routes.node(path),
  );
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const noGraphError = () => expect(screen.queryByText("Could not load the graph view.")).toBeNull();
const nodeCalls = () => api.apiFetch.mock.calls.filter(([p]) => !/\/(documents|history)/.test(String(p)));

describe("NodeView closed thread", () => {
  const thread = (closed_on?: string) => () => Promise.resolve(node({ node_type: "OpenThread", closed_on }));
  const kind = () => document.querySelector(".article-kind")!;
  const controls = () => ["button", "link", "textbox", "checkbox", "combobox"].map((role) => screen.queryAllByRole(role).length).concat(document.querySelectorAll("form").length);
  const loaded = async () => {
    await screen.findByText("Alias added: first alias");
    await screen.findByText("Preview 1");
  };

  it("shows Closed and the date next to the type, outside the title", async () => {
    routes.node = thread("2026-12-31");
    mount();
    await loaded();
    expect(kind().textContent).toBe("Open thread · Closed 2026-12-31 n:abc123");
    expect(kind().querySelector("time")).toHaveAttribute("datetime", "2026-12-31");
    expect(screen.getByRole("heading", { level: 1 })).toHaveAccessibleName("Alder");
  });

  it("leaves an open thread as it was", async () => {
    routes.node = thread();
    mount();
    await loaded();
    expect(kind().textContent).toBe("Open thread n:abc123");
    expect(screen.queryByText(/Closed/)).toBeNull();
  });

  it("adds no control to the closed page", async () => {
    routes.node = thread();
    mount();
    await loaded();
    const open = controls();
    cleanup();
    routes.node = thread("2026-12-31");
    mount();
    await loaded();
    expect(kind().textContent).toContain("Closed");
    expect(controls()).toEqual(open);
  });
});

describe("NodeView page states", () => {
  it("links to its timeline without reading it", async () => {
    mount();
    const link = await screen.findByRole("link", { name: "View timeline" });
    expect(link).toHaveAttribute("href", "/timeline?node=abc123");
    expect(api.apiFetch.mock.calls.filter(([p]) => String(p).includes("/timeline"))).toEqual([]);
  });

  it("loading", async () => {
    routes.node = () => new Promise(() => {});
    mount();
    expect(await screen.findByRole("status", { name: "Loading entity" })).toBeInTheDocument();
  });

  it("404 shows not-found copy and Index link without Retry", async () => {
    routes.node = () => Promise.reject(new ApiError(404, null));
    mount();
    expect(await screen.findByText("This entity was not found.", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Index" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("409 shows the ambiguous copy", async () => {
    routes.node = () => Promise.reject(new ApiError(409, { error: "ambiguous" }));
    mount();
    expect(await screen.findByText("This short handle now matches more than one entity.", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Search" })).toBeInTheDocument();
  });

  it("410 shows the tombstone with the typed handle and no content", async () => {
    routes.node = () => Promise.reject(new ApiError(410, { error: "forgotten" }));
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: "Forgotten" }, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.getByText("This entity was forgotten. Its content has been erased.")).toBeInTheDocument();
    expect(screen.getByText("n:abc123")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText("Alder")).toBeNull();
  });

  it("500 shows ErrorState and Retry refetches", async () => {
    routes.node = vi.fn().mockRejectedValue(new ApiError(500, null));
    mount();
    expect(await screen.findByText("Could not load this entity.", {}, { timeout: 4000 })).toBeInTheDocument();
    const before = nodeCalls().length;
    routes.node = () => Promise.resolve(node());
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Alder" })).toBeInTheDocument();
    expect(nodeCalls().length).toBeGreaterThan(before);
  });

  it("full: header, aliases, connections list", async () => {
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: "Alder" })).toBeInTheDocument();
    expect(screen.getByText("n:abc123")).toBeInTheDocument();
    expect(screen.getByText("alder b.")).toBeInTheDocument();
    expect(screen.getByRole("article")).toHaveAccessibleName("Alder");
    const connections = screen.getByRole("region", { name: "Connections" });
    expect(within(connections).getAllByRole("listitem")).toHaveLength(2);
    expect(screen.queryByRole("table", { name: /Links/ })).toBeNull();
    expect(within(screen.getByRole("main")).queryByRole("link", { name: "Index" })).toBeNull();
  });

  it("empty sub-parts: no summary, aliases, connections", async () => {
    routes.node = () => Promise.resolve(node({ summary: null, aliases: [], links: [] }));
    mount();
    expect(await screen.findByText("No summary yet.")).toBeInTheDocument();
    expect(screen.queryByText("No aliases.")).toBeNull();
    expect(screen.queryByText("Also known as")).toBeNull();
    expect(screen.getByText("No connections yet. Agents add them when they remember how things relate.")).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "In my words" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "From agents" })).toBeInTheDocument();
  });

  it("redirects a loser handle by replace with one node fetch and a notice", async () => {
    routes.node = () => Promise.resolve(node({ redirected_from: "n:old999" }));
    const app = mount("/nodes/old999");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/nodes/abc123"));
    expect(await screen.findByText("n:old999 was merged into this entity.")).toBeInTheDocument();
    expect(nodeCalls()).toHaveLength(1);
    expect(app.router.history.length).toBe(1);
    const urls = api.apiFetch.mock.calls.map(([p]) => String(p));
    expect(urls.filter((u) => u.includes("old999") && /\/(documents|history)/.test(u))).toEqual([]);
    for (const author of ["user", "agent"]) {
      expect(urls.filter((u) => u.includes("abc123") && u.includes(`/documents?author=${author}`))).toHaveLength(1);
    }
    expect(urls.filter((u) => u.includes("abc123") && u.includes("/history"))).toHaveLength(1);
    expect(screen.getByRole("heading", { level: 1, name: "Alder" })).not.toHaveFocus();
  });
});

describe("NodeView article", () => {
  const withMention = (over: Partial<NodeDetail> = {}) => node({ summary: "Alder met Bea at the kiln.", ...over });
  const summary = () => document.querySelector(".article-summary") as HTMLElement;
  const bea = (path: string): NodeDetail | Promise<never> =>
    path.includes("bea777") ? node({ handle: "n:bea777", name: "Bea", summary: "Quiet neighbour", aliases: [], links: [] }) : withMention();

  it("direct link makes the exact request set and builds the map without a graph request", async () => {
    routes.node = () => Promise.resolve(withMention());
    mount();
    await screen.findByRole("heading", { level: 1, name: "Alder" });
    await screen.findByText("1 document you wrote");
    await screen.findByText("Alias added: first alias");
    expect(api.getSession).toHaveBeenCalledTimes(1);
    const urls = api.apiFetch.mock.calls.map(([p]) => String(p));
    expect(urls).toHaveLength(4);
    expect(urls.filter((u) => /graph|search/.test(u))).toEqual([]);
    await waitFor(() => expect(fake.state.news).toBe(1));
    noGraphError();
  });

  it("links a neighbor mentioned in the summary and previews it only after the delay", async () => {
    routes.node = () => Promise.resolve(withMention());
    mount();
    await screen.findByRole("heading", { level: 1, name: "Alder" });
    const link = await within(summary()).findByRole("link", { name: "Bea" });
    expect(link).toHaveAttribute("href", "/nodes/bea777");
    await screen.findByText("Alias added: first alias");
    const before = api.apiFetch.mock.calls.length;
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    await user.hover(link);
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(api.apiFetch.mock.calls.length).toBe(before);
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(api.apiFetch.mock.calls.slice(before).map(([p]) => String(p))).toEqual([expect.stringMatching(/\/api\/nodes\/bea777$/)]);
    expect(fake.state.news).toBe(1);
    expect(api.apiFetch.mock.calls.map(([p]) => String(p)).filter((u) => /graph|search/.test(u))).toEqual([]);
  });

  it("following a summary link opens the neighbor, focuses its h1 and fetches once", async () => {
    routes.node = (p) => Promise.resolve(bea(p));
    mount();
    await screen.findByText("Alias added: first alias");
    await userEvent.click(await within(summary()).findByRole("link", { name: "Bea" }));
    const h1 = await screen.findByRole("heading", { level: 1, name: "Bea" });
    await waitFor(() => expect(h1).toHaveFocus());
    await screen.findByText("Alias added: first alias");
    const urls = api.apiFetch.mock.calls.map(([p]) => String(p));
    expect(urls.filter((u) => u.includes("bea777"))).toHaveLength(4);
    expect(urls.filter((u) => /graph|search/.test(u))).toEqual([]);
  });

  it("back and forward within staleTime add no calls and refocus the h1", async () => {
    routes.node = (p) => Promise.resolve(bea(p));
    const app = mount();
    await screen.findByText("Alias added: first alias");
    await userEvent.click(await within(summary()).findByRole("link", { name: "Bea" }));
    await screen.findByRole("heading", { level: 1, name: "Bea" });
    await screen.findByText("Alias added: first alias");
    const before = api.apiFetch.mock.calls.length;
    app.router.history.back();
    const h1 = await screen.findByRole("heading", { level: 1, name: "Alder" });
    await waitFor(() => expect(h1).toHaveFocus());
    app.router.history.forward();
    const h1b = await screen.findByRole("heading", { level: 1, name: "Bea" });
    await waitFor(() => expect(h1b).toHaveFocus());
    expect(api.apiFetch.mock.calls.length).toBe(before);
  });

  it("forgotten after visit: tombstone, no cached name, refetch on Back", async () => {
    let aliceCalls = 0;
    let release: (n: NodeDetail) => void = () => {};
    routes.node = (p) => {
      if (p.includes("bea777")) return Promise.reject(new ApiError(410, { error: "forgotten" }));
      aliceCalls += 1;
      if (aliceCalls === 1) return Promise.resolve(withMention());
      return new Promise<NodeDetail>((r) => { release = r; });
    };
    const app = mount();
    await screen.findByText("Alias added: first alias");
    await userEvent.click(await within(summary()).findByRole("link", { name: "Bea" }));
    await screen.findByRole("heading", { level: 1, name: "Forgotten" }, { timeout: 3000 });
    expect(screen.getByText("n:bea777")).toBeInTheDocument();
    expect(within(screen.getByRole("main")).queryByText(/Bea/)).toBeNull();
    expect(app.queryClient.getQueryData(["node", "bea777"])).toBeUndefined();
    app.router.history.back();
    await waitFor(() => expect(aliceCalls).toBe(2));
    expect(screen.queryByRole("heading", { level: 1, name: "Alder" })).toBeNull();
    release(node({ links: [], summary: "Alder alone." }));
    const h1 = await screen.findByRole("heading", { level: 1, name: "Alder" });
    expect(within(screen.getByRole("main")).queryByText(/Bea/)).toBeNull();
    await waitFor(() => expect(h1).toHaveFocus());
  });

  it("leaves ambiguous neighbors unlinked in the summary and tells them apart in the list", async () => {
    const ana = (handle: string): NodeDetail["links"][number] =>
      ({ dir: "out", edge_type: "friend_of", other_handle: handle, other_name: "Ana", other_type: "Person", note: null });
    routes.node = () => Promise.resolve(node({ summary: "Alder knows Ana well.", links: [ana("n:ana111"), ana("n:ana222")] }));
    mount();
    await screen.findByRole("heading", { level: 1, name: "Alder" });
    expect(within(summary()).queryByRole("link")).toBeNull();
    const list = screen.getByRole("region", { name: "Connections" });
    expect(within(list).getByText(/n:ana111/)).toBeInTheDocument();
    expect(within(list).getByText(/n:ana222/)).toBeInTheDocument();
  });

  it("does not link a name that is not a neighbor", async () => {
    routes.node = () => Promise.resolve(node({ summary: "Alder met Dov at the kiln." }));
    mount();
    await screen.findByRole("heading", { level: 1, name: "Alder" });
    expect(within(summary()).queryByRole("link")).toBeNull();
  });

  it("renders a long single-word name unchanged", async () => {
    const long = "Wolfeschlegelsteinhausenbergerdorff".repeat(2).slice(0, 60);
    routes.node = () => Promise.resolve(node({ name: long }));
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: long })).toHaveTextContent(long);
  });

  it("missing summary keeps aliases, connections and sections", async () => {
    routes.node = () => Promise.resolve(node({ summary: "   " }));
    mount();
    expect(await screen.findByText("No summary yet.")).toBeInTheDocument();
    expect(screen.getByText("alder b.")).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Connections" })).toBeInTheDocument();
    expect(await screen.findByText("1 document you wrote")).toBeInTheDocument();
  });

  it("a failing history keeps the summary link and the connections list", async () => {
    routes.node = () => Promise.resolve(withMention());
    routes.history = () => Promise.reject(new ApiError(500, null));
    mount();
    expect(await screen.findByText("Could not load history.", {}, { timeout: 4000 })).toBeInTheDocument();
    expect(within(summary()).getByRole("link", { name: "Bea" })).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Connections" })).getAllByRole("listitem")).toHaveLength(2);
  });
});

describe("NodeView sources region", () => {
  const region = () => screen.getByRole("region", { name: "In my words" });

  it("loading", async () => {
    routes.docs = () => new Promise(() => {});
    mount();
    expect(await screen.findByRole("status", { name: "Loading documents you wrote" })).toBeInTheDocument();
  });

  it("empty", async () => {
    routes.docs = () => Promise.resolve(docsPage([], null));
    mount();
    expect(await screen.findByText("No document you wrote is linked to this page yet.")).toBeInTheDocument();
  });

  it("error then Retry", async () => {
    routes.docs = () => Promise.reject(new ApiError(500, null));
    mount();
    expect(await screen.findByText("Could not load documents you wrote.", {}, { timeout: 4000 })).toBeInTheDocument();
    routes.docs = () => Promise.resolve(docsPage([doc(1)], null));
    await userEvent.click(within(region()).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("1 document you wrote")).toBeInTheDocument();
  });

  it("full, and Show more passes the cursor", async () => {
    routes.docs = (path) =>
      Promise.resolve(path.includes("after=c1") ? docsPage([doc(2)], null, 2) : docsPage([doc(1)], "c1", 2));
    mount();
    expect(await screen.findByText("2 documents you wrote")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show more in my words" }));
    expect(await screen.findByText("Preview 2")).toBeInTheDocument();
    expect(screen.getByText("Preview 1")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Show more in my words" })).toBeNull();
  });

  it("load-more failure shows an inline error and Retry loads the page", async () => {
    let fail = true;
    routes.docs = (path) => {
      if (!path.includes("after=c1")) return Promise.resolve(docsPage([doc(1)], "c1", 2));
      return fail ? Promise.reject(new ApiError(500, null)) : Promise.resolve(docsPage([doc(2)], null, 2));
    };
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Show more in my words" }));
    expect(await screen.findByText("Could not load more documents you wrote.", {}, { timeout: 4000 })).toBeInTheDocument();
    expect(screen.getByText("Preview 1")).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(region()).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Preview 2")).toBeInTheDocument();
  });
});

describe("NodeView history region", () => {
  it("loading", async () => {
    routes.history = () => new Promise(() => {});
    mount();
    expect(await screen.findByRole("status", { name: "Loading history" })).toBeInTheDocument();
  });

  it("empty", async () => {
    routes.history = () => Promise.resolve({ items: [], next: null });
    mount();
    expect(await screen.findByText("No changes recorded.")).toBeInTheDocument();
  });

  it("error then Retry", async () => {
    routes.history = () => Promise.reject(new ApiError(500, null));
    mount();
    expect(await screen.findByText("Could not load history.", {}, { timeout: 4000 })).toBeInTheDocument();
    routes.history = () => Promise.resolve(histPage("fresh alias", null));
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Alias added: fresh alias")).toBeInTheDocument();
  });

  it("Show older changes passes before and appends", async () => {
    routes.history = (path) => Promise.resolve(path.includes("before=h1") ? histPage("older alias", null) : histPage("newer alias", "h1"));
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Show older changes" }));
    expect(await screen.findByText("Alias added: older alias")).toBeInTheDocument();
    expect(screen.getByText("Alias added: newer alias")).toBeInTheDocument();
  });

  it("load-more failure is inline and retryable", async () => {
    let fail = true;
    routes.history = (path) => {
      if (!path.includes("before=h1")) return Promise.resolve(histPage("newer alias", "h1"));
      return fail ? Promise.reject(new ApiError(500, null)) : Promise.resolve(histPage("older alias", null));
    };
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Show older changes" }));
    expect(await screen.findByText("Could not load more changes.", {}, { timeout: 4000 })).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Alias added: older alias")).toBeInTheDocument();
  });
});

describe("NodeView local map", () => {
  const bea = (path: string): NodeDetail =>
    path.includes("bea777") ? node({ handle: "n:bea777", name: "Bea", aliases: [], links: [] }) : node({ summary: "Alder met Bea at the kiln." });
  const settled = async () => {
    await screen.findByRole("heading", { level: 1, name: "Alder" });
    await screen.findByText("Alias added: first alias");
    await waitFor(() => expect(fake.state.news).toBe(1));
  };

  it("builds nothing while the map never intersects", async () => {
    vi.stubGlobal("IntersectionObserver", class { observe() {} unobserve() {} disconnect() {} });
    mount();
    await screen.findByText("Alias added: first alias");
    expect(screen.getByRole("complementary", { name: "Nearby pages" })).toBeInTheDocument();
    expect(fake.state.news).toBe(0);
    expect(within(screen.getByRole("region", { name: "Connections" })).getAllByRole("listitem")).toHaveLength(2);
  });

  it("shows no map and builds nothing for an isolated article", async () => {
    routes.node = () => Promise.resolve(node({ links: [] }));
    mount();
    await screen.findByText("No connections yet. Agents add them when they remember how things relate.");
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(fake.state.news).toBe(0);
  });

  it("shows no map for 404 and 410 entries", async () => {
    routes.node = () => Promise.reject(new ApiError(410, { error: "forgotten" }));
    mount();
    await screen.findByRole("heading", { level: 1, name: "Forgotten" }, { timeout: 3000 });
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(fake.state.news).toBe(0);
  });

  it("camera keys, expand and Escape make no requests", async () => {
    mount();
    await settled();
    const before = api.apiFetch.mock.calls.length;
    const group = screen.getByRole("group", { name: "Map of Alder and 2 connected pages." });
    group.focus();
    await userEvent.keyboard("{ArrowRight}+0");
    await userEvent.click(screen.getByRole("button", { name: "Zoom in" }));
    await userEvent.click(screen.getByRole("button", { name: "Expand map" }));
    await userEvent.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: "Expand map" })).toHaveFocus();
    expect(api.apiFetch.mock.calls.length).toBe(before);
    expect(fake.state.news).toBe(1);
  });

  it("a canvas click opens the uncached neighbor and seeds its map from the store", async () => {
    routes.node = (p) => Promise.resolve(bea(p));
    mount();
    await settled();
    const alder = fake.state.graphData[0]?.nodes.find((n) => n.handle === "n:abc123");
    Object.assign(alder ?? {}, { x: 10, y: 20 });
    await act(async () => fake.state.onNodeClick?.({ handle: "n:bea777" }));
    const h1 = await screen.findByRole("heading", { level: 1, name: "Bea" });
    await waitFor(() => expect(h1).toHaveFocus());
    expect(api.apiFetch.mock.calls.map(([p]) => String(p)).filter((u) => u.includes("bea777"))).toHaveLength(4);
    expect(screen.queryByRole("complementary")).toBeNull();
  });

  const lastNodes = () => fake.state.graphData.at(-1)?.nodes ?? [];
  const place = (handle: string, x: number, y: number) =>
    Object.assign(fake.state.graphData.at(-1)?.nodes.find((n) => n.handle === handle) ?? {}, { x, y });

  it("seeds the stored coordinates of the previous map into the next article's graphData", async () => {
    const toAlder: NodeDetail["links"][number] = { dir: "in", edge_type: "friend_of", other_handle: "n:abc123", other_name: "Alder", other_type: "Person", note: null };
    routes.node = (p) => Promise.resolve(p.includes("bea777") ? node({ handle: "n:bea777", name: "Bea", aliases: [], links: [toAlder] }) : bea(p));
    mount();
    await settled();
    place("n:abc123", 10, 20);
    await act(async () => fake.state.onNodeClick?.({ handle: "n:bea777" }));
    const h1 = await screen.findByRole("heading", { level: 1, name: "Bea" });
    await waitFor(() => expect(h1).toHaveFocus());
    await waitFor(() => expect(fake.state.news).toBe(2));
    await waitFor(() => expect(fake.state.graphData).toHaveLength(2));
    expect(lastNodes().find((n) => n.handle === "n:abc123")).toMatchObject({ x: 10, y: 20 });
  });

  it("drops a forgotten neighbor when Back rebuilds the cached article's map", async () => {
    routes.node = (p) => (p.includes("bea777") ? Promise.reject(new ApiError(410, { error: "forgotten" })) : Promise.resolve(bea(p)));
    const app = mount();
    await settled();
    place("n:bea777", 5, 6);
    await act(async () => fake.state.onNodeClick?.({ handle: "n:bea777" }));
    await screen.findByRole("heading", { level: 1, name: "Forgotten" }, { timeout: 3000 });
    app.router.history.back();
    await screen.findByRole("heading", { level: 1, name: "Alder" });
    await waitFor(() => expect(fake.state.news).toBe(2));
    await waitFor(() => expect(fake.state.graphData).toHaveLength(2));
    // The forgotten neighbor is filtered out entirely, coordinates and all.
    expect(lastNodes().map((n) => n.handle)).toEqual(["n:abc123", "n:ced888"]);
  });

  it("returns to a cached article on the same instance with one more graphData", async () => {
    routes.node = (p) => Promise.resolve(bea(p).links.length ? bea(p) : node({ handle: "n:bea777", name: "Bea", aliases: [], links: [{ dir: "in", edge_type: "friend_of", other_handle: "n:abc123", other_name: "Alder", other_type: "Person", note: null }] }));
    const app = mount();
    await settled();
    await act(async () => fake.state.onNodeClick?.({ handle: "n:bea777" }));
    const h1 = await screen.findByRole("heading", { level: 1, name: "Bea" });
    await waitFor(() => expect(h1).toHaveFocus());
    await waitFor(() => expect(fake.state.news).toBe(2));
    const before = api.apiFetch.mock.calls.length;
    app.router.history.back();
    const back = await screen.findByRole("heading", { level: 1, name: "Alder" });
    await waitFor(() => expect(back).toHaveFocus());
    expect(api.apiFetch.mock.calls.length).toBe(before);
    noGraphError();
  });

  it("following a page from the expanded map focuses the new h1 and leaves nothing inert", async () => {
    routes.node = (p) => Promise.resolve(bea(p));
    mount();
    await settled();
    await userEvent.click(screen.getByRole("button", { name: "Expand map" }));
    expect(document.querySelectorAll("[inert]").length).toBeGreaterThan(0);
    const list = screen.getByRole("heading", { level: 3, name: "Connections" }).closest("section") as HTMLElement;
    await userEvent.click(within(list).getByRole("link", { name: "Bea" }));
    const h1 = await screen.findByRole("heading", { level: 1, name: "Bea" });
    await waitFor(() => expect(h1).toHaveFocus());
    expect(document.querySelectorAll("[inert]")).toHaveLength(0);
    expect(document.querySelector("[data-expanded]")).toBeNull();
  });

  it("paints again on hidden re-entry without a rebuild or request", async () => {
    let report: (visible: boolean) => void = () => {};
    vi.stubGlobal("IntersectionObserver", class {
      constructor(cb: IntersectionObserverCallback) {
        report = (v) => cb([{ isIntersecting: v } as IntersectionObserverEntry], this as unknown as IntersectionObserver);
      }
      observe() { report(true); }
      unobserve() {}
      disconnect() {}
    });
    mount();
    await settled();
    const before = api.apiFetch.mock.calls.length;
    const data = fake.state.graphData.length;
    act(() => report(false));
    expect(fake.state.calls).toContain("pauseAnimation");
    act(() => report(true));
    expect(fake.state.calls).toContain("resumeAnimation");
    expect(api.apiFetch.mock.calls.length).toBe(before);
    expect(fake.state.graphData.length).toBe(data);
    expect(fake.state.news).toBe(1);
  });

  it("a canvas failure keeps the article usable and offers Retry inside the map", async () => {
    fake.state.fail = true;
    mount();
    const aside = await screen.findByRole("complementary", { name: "Nearby pages" });
    expect(await within(aside).findByText("Could not load the graph view.")).toBeInTheDocument();
    expect(within(aside).getByRole("button", { name: "Retry" })).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Connections" })).getAllByRole("listitem")).toHaveLength(2);
    expect(await screen.findByText("1 document you wrote")).toBeInTheDocument();
  });

  it("a palette change makes no request and no rebuild", async () => {
    mount();
    await settled();
    const before = api.apiFetch.mock.calls.length;
    await act(async () => {
      document.documentElement.setAttribute("data-palette", "grove");
      await Promise.resolve();
    });
    expect(api.apiFetch.mock.calls.length).toBe(before);
    expect(fake.state.news).toBe(1);
  });
});
