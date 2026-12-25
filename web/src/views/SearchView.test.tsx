import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createApp } from "../router";
import type { SearchDoc, SearchNode, SearchResponse } from "../types/api";

const session = vi.hoisted(() => ({ getSession: vi.fn(), login: vi.fn(), logout: vi.fn() }));
vi.mock("../api/session", () => session);

const page = (name: string, key = name.toLowerCase().replace(/\W/g, "")): SearchNode => ({
  handle: `n:${key}`, name, node_type: "Person", aliases: [], summary: `About ${name}.`,
});
const doc = (key: string, over: Partial<SearchDoc> = {}): SearchDoc => ({
  handle: `d:${key}`, date: "2026-09-14", kind: "journal", author: "user", client: "helper-agent", lang: "es",
  node_names: [], excerpt: `Excerpt ${key}.`, ...over,
});
const response = (over: Partial<SearchResponse> = {}): SearchResponse => ({
  nodes: [page("Zoe Quill"), page("Abel Crane")], docs: [doc("x4b8tq")], beyond_caps: 0, semantic: "on", ...over,
});
const none = { nodes: [], docs: [] };

type Answer = Response | Promise<Response>;
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const held = () => new Promise<Response>(() => {});
const fetchMock = vi.fn();
let search: (params: URLSearchParams) => Answer;
let other: (url: string) => Answer;
const answer = (over: Partial<SearchResponse>) => {
  search = () => json(response(over));
};

function mount(path: string) {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

const field = () => screen.getByRole("combobox", { name: "Search pages and memories" });
const control = (name: string) => screen.getByLabelText(name);
const status = () => screen.getAllByRole("status").find((el) => el.tagName === "P")!;
const lens = () => screen.queryByRole("region", { name: "Agent Lens" });
const link = (name: string) => screen.findByRole("link", { name });
const pick = (label: string, value: string) => userEvent.selectOptions(control(label), value);

beforeEach(() => {
  vi.resetAllMocks();
  session.getSession.mockResolvedValue({ expires_in_secs: 100 });
  answer({});
  other = () => json({}, 404);
  fetchMock.mockImplementation(async (url: string) => {
    if (url.startsWith("/api/search/facets")) return json({ clients: ["helper-agent"], langs: ["es"] });
    if (url.startsWith("/api/search")) return search(new URL(url, "http://x").searchParams);
    return other(url);
  });
  vi.stubGlobal("fetch", fetchMock);
});

describe("SearchView", () => {
  it("blank query redirects home with no request", async () => {
    const app = mount("/search");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/"));
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("error retries, with no lens and an empty status", async () => {
    search = () => json({}, 429);
    mount("/search?q=kiln");
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load results.");
    expect(status()).toBeEmptyDOMElement();
    expect(lens()).toBeNull();
    answer({});
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await link("Zoe Quill")).toBeInTheDocument();
  });

  it("an exact name plus Enter keeps the server order and opens nothing", async () => {
    other = () => json({ pages: [{ handle: "n:abelcrane", name: "Abel Crane", node_type: "Person", alias: null }] });
    const app = mount("/search?q=kiln");
    await link("Zoe Quill");
    await userEvent.clear(field());
    await userEvent.type(field(), "Abel Crane{Enter}");
    await waitFor(() => expect(app.router.state.location.href).toBe("/search?q=Abel+Crane"));
    await link("Zoe Quill");
    const names = screen.getAllByRole("link").map((a) => a.textContent).filter((t) => t === "Zoe Quill" || t === "Abel Crane");
    expect(names).toEqual(["Zoe Quill", "Abel Crane"]);
    expect(app.router.state.location.pathname).toBe("/search");
  });

  it("identifies pages and sources without inferring the author from the client", async () => {
    answer({ docs: [doc("x4b8tq"), doc("m2n3p4", { date: "2026-09-15", author: "agent", client: "notes-app" })] });
    mount("/search?q=horno");
    expect(await link("Zoe Quill")).toHaveAttribute("href", "/nodes/zoequill");
    const mine = screen.getByRole("link", { name: "2026-09-14 Journal" }).closest("li")!;
    expect(within(mine).getByText("Written by you")).toBeInTheDocument();
    expect(within(mine).getByText("Saved from helper-agent")).toBeInTheDocument();
    expect(within(mine).getByText("Excerpt x4b8tq.")).toHaveAttribute("lang", "es");
    const theirs = screen.getByRole("link", { name: "2026-09-15 Journal" }).closest("li")!;
    expect(within(theirs).getByText("Written by an agent")).toBeInTheDocument();
    expect(within(theirs).getByText("Saved from notes-app")).toBeInTheDocument();
    expect(status().textContent).toBe("2 pages and 2 source documents.");
    expect(screen.getByRole("heading", { name: "Pages 2" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Source documents 2" })).toBeInTheDocument();
  });

  it("document-only matches open the reader", async () => {
    answer({ nodes: [] });
    mount("/search?q=horno");
    expect(await link("2026-09-14 Journal")).toHaveAttribute("href", "/docs/x4b8tq");
    expect(screen.getByText("No matching pages.")).toBeInTheDocument();
    expect(status().textContent).toBe("0 pages and 1 source document.");
  });

  it.each([
    ["", { nodes: [] }, "No matching pages."],
    ["&type=Person", { nodes: [] }, "No pages of this type match."],
    ["&lang=es", { nodes: [] }, "No matching pages."],
    ["", { docs: [] }, "No matching documents."],
    ["&lang=es", { docs: [] }, "No documents match with these filters."],
    ["&type=Person", { docs: [] }, "No matching documents."],
  ])("one empty list with %s %o", async (filter, over, message) => {
    answer(over);
    mount(`/search?q=horno${filter}`);
    expect(await screen.findByText(message)).toBeInTheDocument();
  });

  const many = (n: number) => Array.from({ length: n }, (_, i) => page(`Page ${i}`));
  const narrow = "Use more specific words or a filter.";
  it.each([
    [{ beyond_caps: 7 }, `At least 7 more matches are not listed. ${narrow}`],
    [{ beyond_caps: 1 }, `At least 1 more match is not listed. ${narrow}`],
    [{ nodes: many(50) }, `There may be more matches than the 50 listed. ${narrow}`],
    [{ docs: Array.from({ length: 50 }, (_, i) => doc(`k${i}`)) }, `There may be more matches than the 50 listed. ${narrow}`],
    [{ nodes: many(49) }, ""],
  ])("limit note %#", async (over, note) => {
    answer(over);
    mount("/search?q=horno");
    await waitFor(() => expect(status()).toHaveTextContent("source document"));
    expect(status().textContent!.replace(/^.*?documents?\. ?/, "")).toBe(note);
  });

  it.each([
    ["pending", "Meaning search is still indexing, so only words and connections were used."],
    ["off", "Meaning search is not available, so only words and connections were used."],
    ["on", ""],
  ] as const)("semantic %s, with and without results", async (semantic, note) => {
    search = (p) => json(response({ semantic, ...(p.get("q") === "nothing" ? none : {}) }));
    const app = mount("/search?q=horno");
    await waitFor(() => expect(status().textContent).toBe(`2 pages and 1 source document. ${note}`.trim()));
    await act(() => app.router.navigate({ to: "/search", search: { q: "nothing" } }));
    await waitFor(() => expect(status().textContent).toBe(`No matches. ${note}`.trim()));
    expect(lens()).toBeInTheDocument();
  });

  it.each([
    ["", "No filters are on. With the same words, an agent's search on this server ranks pages and documents in this order."],
    ["&type=Person", "leave out pages an agent"],
    ["&author=user", "leave out documents an agent"],
    ["&type=Person&from=2026-01-01", "leave out pages and documents an agent"],
  ])("Agent Lens with %s", async (filter, text) => {
    mount(`/search?q=horno${filter}`);
    await link("Zoe Quill");
    expect(lens()).toHaveTextContent(text);
    expect(lens()).toHaveTextContent("This is not a record of what an agent read.");
    expect(lens()!.textContent).not.toMatch(/agents see|agent's context|agent (used|saw|was given)|subset|part of/i);
  });

  it("a pending search shows only the skeleton, and a filter change drops the old rows", async () => {
    search = (p) => (p.get("q") === "horno" && !p.get("type") ? json(response()) : p.get("q") === "gone" ? json(response(none)) : held());
    const app = mount("/search?q=horno");
    await link("Zoe Quill");
    await pick("Type", "Place");
    await screen.findByRole("status", { name: "Loading results" });
    expect(screen.queryByRole("link", { name: "Zoe Quill" })).toBeNull();
    await act(() => app.router.navigate({ to: "/search", search: { q: "gone" } }));
    await screen.findByText(/Nothing matches “gone”/);
    await act(() => app.router.navigate({ to: "/search", search: { q: "slow" } }));
    expect(await screen.findByRole("status", { name: "Loading results" })).toHaveAttribute("aria-busy", "true");
    expect(screen.queryByText(/Nothing matches/)).toBeNull();
    expect(status()).toBeEmptyDOMElement();
    expect(lens()).toBeNull();
  });

  const echo = () => {
    search = (p) => json(response({ nodes: [page([p.get("q"), p.get("type"), "hit"].filter(Boolean).join(" "), "hit")] }));
  };
  const at = async (app: ReturnType<typeof mount>, q: string, type: string, lang = "") => {
    const query = new URLSearchParams({ q, ...(type && { type }), ...(lang && { lang }) }).toString();
    await waitFor(() => expect(app.router.state.location.href).toBe(`/search?${query}`));
    expect(await link([q, type, "hit"].filter(Boolean).join(" "))).toBeInTheDocument();
    expect(field()).toHaveValue(q);
    expect(control("Type")).toHaveValue(type);
    await waitFor(() => expect(control("Language")).toHaveValue(lang));
  };

  it("Back and Forward restore searches and filters", async () => {
    echo();
    const app = mount("/search?q=alpha");
    await at(app, "alpha", "");
    await pick("Type", "Person");
    await at(app, "alpha", "Person");
    await pick("Type", "Place");
    await at(app, "alpha", "Place");
    await userEvent.clear(field());
    await userEvent.type(field(), "beta{Enter}");
    await at(app, "beta", "Place");
    act(() => app.router.history.back());
    await at(app, "alpha", "Place");
    act(() => app.router.history.back());
    await at(app, "alpha", "Person");
    act(() => app.router.history.back());
    await at(app, "alpha", "");
    act(() => app.router.history.forward());
    await at(app, "alpha", "Person");
  });

  it.each([
    ["the bar", response({})],
    ["the empty state", response(none)],
  ])("Clear filters from %s pushes and focuses the heading", async (from, data) => {
    search = () => json(data);
    const app = mount("/search?q=alpha&type=Person");
    if (from === "the empty state") await screen.findByText(/with these filters/);
    const buttons = await screen.findAllByRole("button", { name: "Clear filters" });
    await userEvent.click(buttons[from === "the bar" ? 0 : buttons.length - 1]!);
    await waitFor(() => expect(app.router.state.location.href).toBe("/search?q=alpha"));
    expect(screen.getByRole("heading", { level: 1 })).toHaveFocus();
    act(() => app.router.history.back());
    await waitFor(() => expect(app.router.state.location.href).toBe("/search?q=alpha&type=Person"));
  });

  it("dates push once, then replace until blur", async () => {
    echo();
    const app = mount("/search?q=alpha");
    await link("alpha hit");
    fireEvent.change(control("From"), { target: { value: "2026-03-14" } });
    await waitFor(() => expect(app.router.state.location.search).toMatchObject({ from: "2026-03-14" }));
    fireEvent.change(control("From"), { target: { value: "2026-03-15" } });
    await waitFor(() => expect(app.router.state.location.search).toMatchObject({ from: "2026-03-15" }));
    act(() => app.router.history.back());
    await waitFor(() => expect(app.router.state.location.href).toBe("/search?q=alpha"));
    await waitFor(() => expect(control("From")).toHaveValue(""));
  });

  it("a forgotten page does not come back from the search cache", async () => {
    const app = mount("/search?q=horno");
    const hit = await link("Zoe Quill");
    search = held;
    other = () => json({ error: "forgotten" }, 410);
    await userEvent.click(hit);
    await screen.findByText(/was forgotten/);
    act(() => app.router.history.back());
    await screen.findByRole("status", { name: "Loading results" });
    expect(document.body).not.toHaveTextContent("Zoe Quill");
  });

  it("never writes the query to web storage", async () => {
    const write = vi.spyOn(Storage.prototype, "setItem");
    echo();
    const app = mount("/search?q=canary");
    await link("canary hit");
    await pick("Type", "Person");
    await link("canary Person hit");
    await userEvent.click(screen.getByRole("link", { name: "canary Person hit" }));
    act(() => app.router.history.back());
    await link("canary Person hit");
    expect(JSON.stringify([write.mock.calls, { ...localStorage }, { ...sessionStorage }])).not.toContain("canary");
    write.mockRestore();
  });
});
