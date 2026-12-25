import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { Author, DocumentDetail, LibraryDoc, ListPage, NodeDetail } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));
vi.mock("../components/LocalMap", () => ({ LocalMap: () => null }));

const node: NodeDetail = {
  handle: "n:abc123", name: "Alder", node_type: "Person", summary: "Invented neighbour", aliases: [], redirected_from: null,
  links: [{ dir: "out", edge_type: "friend_of", other_handle: "n:bea777", other_name: "Bea", other_type: "Person", note: null }],
};
const doc = (id: string, author: Author, preview: string, lang = "en"): LibraryDoc =>
  ({ handle: `d:${id}`, date: "2026-03-14", kind: "journal", author, client: "cli", lang, preview });
const OWN = doc("own111", "user", "La linterna seguía encendida.", "es");
const AGENT = doc("bot222", "agent", "Summary of the quiet evenings.");

let documents: LibraryDoc[];
let fail: (path: string) => unknown;

const PAGE = 50;
function listing(path: string): ListPage<LibraryDoc> {
  const params = new URLSearchParams(path.split("?")[1]);
  const found = documents.filter((d) => d.author === params.get("author"));
  const start = Number(params.get("after") ?? 0);
  const end = start + PAGE;
  return { items: found.slice(start, end), total: found.length, next: end < found.length ? String(end) : null, prev: null };
}

function reader(path: string): DocumentDetail {
  const found = documents.find((d) => path === `/api/docs/${d.handle.slice(2)}`) ?? OWN;
  const { preview, ...meta } = found;
  return { ...meta, text: `Full text. ${preview}`, nodes: [{ handle: node.handle, name: node.name, node_type: node.node_type }], original: null, occurred_at: "2026-03-14", saved_at: 0 };
}

function answer(path: string): unknown {
  if (path.includes("/documents")) return listing(path);
  if (path.includes("/history")) return { items: [], next: null };
  if (path.startsWith("/api/docs/")) return reader(path);
  return path.endsWith("/bea777") ? { ...node, handle: "n:bea777", name: "Bea", links: [] } : node;
}

const calls = () => api.apiFetch.mock.calls.map(([p]) => String(p));
const mine = () => screen.getByRole("region", { name: "In my words" });
const agents = () => screen.getByRole("region", { name: "From agents" });
const quotes = (region: HTMLElement) => [...region.querySelectorAll("blockquote")].map((q) => q.textContent);

function mount(path = "/nodes/abc123") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

const loaded = () =>
  waitFor(() => {
    mine();
    agents();
    expect(screen.queryAllByRole("status", { name: /^Loading/ })).toEqual([]);
  });

beforeEach(() => {
  vi.resetAllMocks();
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  documents = [OWN, AGENT];
  fail = () => undefined;
  api.apiFetch.mockImplementation(async (path: string) => fail(path) ?? answer(path));
});

const rejectWith = (status: number, when: (path: string) => boolean) => (path: string) =>
  when(path) ? Promise.reject(new ApiError(status, null)) : undefined;

describe("article sources", () => {
  it("keeps each author in its own section", async () => {
    mount();
    await loaded();
    for (const [region, d, count] of [
      [mine(), OWN, "1 document you wrote"],
      [agents(), AGENT, "1 document written by an agent"],
    ] as const) {
      expect(quotes(region)).toEqual([d.preview]);
      expect(region.querySelector("blockquote")).toHaveAttribute("lang", d.lang);
      expect(within(region).getByRole("link", { name: "2026-03-14 Journal" })).toHaveAttribute("href", `/docs/${d.handle.slice(2)}`);
      expect(within(region).getByRole("status")).toHaveTextContent(count);
    }
    expect(within(agents()).getByText("Written by an agent")).toBeInTheDocument();
    expect(within(mine()).queryByText("Written by an agent")).toBeNull();
  });

  it("und sets no lang on the excerpt", async () => {
    documents = [doc("own111", "user", "Untagged.", "und")];
    mount();
    await loaded();
    expect(await within(mine()).findByText("Untagged.")).not.toHaveAttribute("lang");
  });

  it("fifty newer agent documents do not bury the owner's one", async () => {
    documents = [...Array.from({ length: 50 }, (_, i) => doc(`bot${i}`, "agent", `Agent ${i}`)), OWN];
    mount();
    await loaded();
    expect(quotes(mine())).toEqual([OWN.preview]);
  });

  it("Show more sends its author and cursor and leaves the other section alone", async () => {
    documents = [...Array.from({ length: 52 }, (_, i) => doc(`bot${i}`, "agent", `Agent ${i}`)), OWN];
    mount();
    await loaded();
    const before = mine().innerHTML;
    const seen = calls().length;
    await userEvent.click(within(agents()).getByRole("button", { name: "Show more from agents" }));
    await within(agents()).findByText("Agent 51");
    expect(calls().slice(seen)).toEqual(["/api/nodes/abc123/documents?author=agent&after=50"]);
    expect(mine().innerHTML).toBe(before);
  });

  it("no sources shows both empty lines and no quote", async () => {
    documents = [];
    mount();
    expect(await screen.findByText("No document you wrote is linked to this page yet.")).toBeInTheDocument();
    expect(await screen.findByText("No document written by an agent is linked to this page yet.")).toBeInTheDocument();
    expect(document.querySelector("blockquote")).toBeNull();
  });

  it.each(["", "  \n "])("a blank excerpt %j says so and keeps the link", async (preview) => {
    documents = [doc("own111", "user", preview)];
    mount();
    expect(await screen.findByText("No excerpt available.")).toBeInTheDocument();
    expect(document.querySelector("blockquote")).toBeNull();
    expect(within(mine()).getByRole("link", { name: "2026-03-14 Journal" })).toHaveAttribute("href", "/docs/own111");
  });

  it("opening an article downloads no document", async () => {
    mount();
    await loaded();
    expect(calls().filter((p) => p.startsWith("/api/docs/"))).toEqual([]);
  });

  it("one failed section leaves the rest usable, and Retry fixes it", async () => {
    fail = rejectWith(500, (p) => p.includes("author=agent"));
    mount();
    expect(await screen.findByText("Could not load documents written by agents.", {}, { timeout: 4000 })).toBeInTheDocument();
    expect(quotes(mine())).toEqual([OWN.preview]);
    expect(screen.getByText("Invented neighbour")).toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Connections" })).getByRole("link", { name: "Bea" })).toBeInTheDocument();
    fail = () => undefined;
    await userEvent.click(within(agents()).getByRole("button", { name: "Retry" }));
    expect(await within(agents()).findByText(AGENT.preview)).toBeInTheDocument();
  });
});

describe("returning from a source", () => {
  const open = () => userEvent.click(within(mine()).getByRole("link", { name: "2026-03-14 Journal" }));
  const hold = () => {
    let release = () => {};
    const gate = new Promise<void>((r) => { release = r; });
    api.apiFetch.mockImplementation(async (path: string) => { await gate; return answer(path); });
    return release;
  };

  it("a source that fails shows the reader error, and Back keeps the excerpts", async () => {
    fail = rejectWith(500, (p) => p.startsWith("/api/docs/"));
    const app = mount();
    await loaded();
    await open();
    expect(await screen.findByText("Could not load this document.", {}, { timeout: 4000 })).toBeInTheDocument();
    app.router.history.back();
    await loaded();
    expect(quotes(mine())).toEqual([OWN.preview]);
    expect(quotes(agents())).toEqual([AGENT.preview]);
  });

  it("returns with the same trail and no new request while fresh", async () => {
    const app = mount();
    await loaded();
    await userEvent.click(within(screen.getByRole("region", { name: "Connections" })).getByRole("link", { name: "Bea" }));
    await screen.findByRole("heading", { level: 1, name: "Bea" });
    await loaded();
    const trail = () => screen.getByRole("navigation", { name: "Memory trail" }).textContent;
    const before = trail();
    expect(before).toContain("Alder");
    await open();
    await screen.findByRole("article");
    const seen = calls().length;
    app.router.history.back();
    await loaded();
    expect(trail()).toBe(before);
    expect(calls()).toHaveLength(seen);
  });

  it("a forgotten document leaves no stale excerpt on Back", async () => {
    fail = rejectWith(410, (p) => p.startsWith("/api/docs/"));
    const app = mount();
    await loaded();
    await open();
    await screen.findByRole("heading", { level: 1, name: "Forgotten" }, { timeout: 3000 });
    documents = [AGENT];
    const release = hold();
    const seen = calls().length;
    app.router.history.back();
    await waitFor(() => expect(calls().length).toBeGreaterThan(seen));
    expect(screen.queryByText(OWN.preview)).toBeNull();
    release();
    expect(await screen.findByText("No document you wrote is linked to this page yet.")).toBeInTheDocument();
    expect(screen.queryByText(OWN.preview)).toBeNull();
  });

  it("a forgotten entity leaves no name in the cached reader on Back", async () => {
    fail = rejectWith(410, (p) => p === "/api/nodes/abc123");
    const app = mount("/docs/own111");
    await userEvent.click(await screen.findByRole("link", { name: "Alder" }));
    await screen.findByRole("heading", { level: 1, name: "Forgotten" }, { timeout: 3000 });
    const release = hold();
    const seen = calls().length;
    app.router.history.back();
    await waitFor(() => expect(calls().length).toBeGreaterThan(seen));
    expect(screen.queryByText("Alder")).toBeNull();
    release();
  });
});
