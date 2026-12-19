import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { HistoryPage, LibraryDoc, ListPage, NodeDetail } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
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
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  routes = {
    node: () => Promise.resolve(node()),
    docs: () => Promise.resolve(docsPage([doc(1)], null)),
    history: () => Promise.resolve(histPage("first alias", null)),
  };
  api.apiFetch.mockImplementation((path: string) =>
    path.includes("/documents") ? routes.docs(path) : path.includes("/history") ? routes.history(path) : routes.node(path),
  );
});

const nodeCalls = () => api.apiFetch.mock.calls.filter(([p]) => !/\/(documents|history)/.test(String(p)));

describe("NodeView page states", () => {
  it("loading", async () => {
    routes.node = () => new Promise(() => {});
    mount();
    expect(await screen.findByRole("status", { name: "Loading entity" })).toBeInTheDocument();
  });

  it("404 shows not-found copy and Library link without Retry", async () => {
    routes.node = () => Promise.reject(new ApiError(404, null));
    mount();
    expect(await screen.findByText("This entity was not found.", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Library" })).toBeInTheDocument();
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

  it("full: header, aliases, link captions", async () => {
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: "Alder" })).toBeInTheDocument();
    expect(screen.getByText("n:abc123")).toBeInTheDocument();
    expect(screen.getByText("Invented neighbour")).toBeInTheDocument();
    expect(screen.getByText("alder b.")).toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Links from Alder" })).toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Links to Alder" })).toBeInTheDocument();
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Library" })).toBeInTheDocument();
  });

  it("empty sub-parts: no summary, aliases, links", async () => {
    routes.node = () => Promise.resolve(node({ summary: null, aliases: [], links: [] }));
    mount();
    expect(await screen.findByText("No summary yet.")).toBeInTheDocument();
    expect(screen.getByText("No aliases.")).toBeInTheDocument();
    expect(screen.getByText("No links yet. Agents add links when they remember how things relate.")).toBeInTheDocument();
  });

  it("redirects a loser handle by replace with one node fetch and a notice", async () => {
    routes.node = () => Promise.resolve(node({ redirected_from: "n:old999" }));
    const app = mount("/nodes/old999");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/nodes/abc123"));
    expect(await screen.findByText("n:old999 was merged into this entity.")).toBeInTheDocument();
    expect(nodeCalls()).toHaveLength(1);
    expect(app.router.history.length).toBe(1);
  });
});

describe("NodeView documents region", () => {
  const region = () => screen.getByRole("region", { name: "Documents" });

  it("loading", async () => {
    routes.docs = () => new Promise(() => {});
    mount();
    expect(await screen.findByRole("status", { name: "Loading linked documents" })).toBeInTheDocument();
  });

  it("empty", async () => {
    routes.docs = () => Promise.resolve(docsPage([], null));
    mount();
    expect(await screen.findByText("No documents mention this entity yet.")).toBeInTheDocument();
  });

  it("error then Retry", async () => {
    routes.docs = () => Promise.reject(new ApiError(500, null));
    mount();
    expect(await screen.findByText("Could not load linked documents.", {}, { timeout: 4000 })).toBeInTheDocument();
    routes.docs = () => Promise.resolve(docsPage([doc(1)], null));
    await userEvent.click(within(region()).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("1 linked document")).toBeInTheDocument();
  });

  it("full, and Show more passes the cursor", async () => {
    routes.docs = (path) =>
      Promise.resolve(path.includes("after=c1") ? docsPage([doc(2)], null, 2) : docsPage([doc(1)], "c1", 2));
    mount();
    expect(await screen.findByText("2 linked documents")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show more documents" }));
    expect(await screen.findByText("Preview 2")).toBeInTheDocument();
    expect(screen.getByText("Preview 1")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Show more documents" })).toBeNull();
  });

  it("load-more failure shows an inline error and Retry loads the page", async () => {
    let fail = true;
    routes.docs = (path) => {
      if (!path.includes("after=c1")) return Promise.resolve(docsPage([doc(1)], "c1", 2));
      return fail ? Promise.reject(new ApiError(500, null)) : Promise.resolve(docsPage([doc(2)], null, 2));
    };
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Show more documents" }));
    expect(await screen.findByText("Could not load more documents.", {}, { timeout: 4000 })).toBeInTheDocument();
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
