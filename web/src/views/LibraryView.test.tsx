import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createApp } from "../router";
import type { LibraryDoc, LibraryNode, ListPage } from "../types/api";

const api = vi.hoisted(() => ({ getSession: vi.fn() }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const page = <T,>(items: T[], over: Partial<ListPage<T>> = {}): ListPage<T> => ({ items, total: items.length, next: null, prev: null, ...over });
const node = (name = "Marta Vega", key = "7kq2m9"): LibraryNode => ({ handle: `n:${key}`, name, node_type: "Person", summary: "Potter and friend." });
const doc = (date = "2026-09-14", key = "x4b8tq"): LibraryDoc => ({ handle: `d:${key}`, date, kind: "journal", author: "user", client: "notes-app", lang: "es", preview: "Hoy el horno estaba frio." });

type Reply = { status?: number; body: unknown } | Promise<never>;
let list: (url: URL) => Reply;
let entry: (url: URL) => Reply;
const fetchMock = vi.fn((input: string) => {
  const url = new URL(input, "http://local");
  const reply = url.pathname.startsWith("/api/library") ? list(url) : entry(url);
  return reply instanceof Promise ? reply : Promise.resolve(new Response(JSON.stringify(reply.body), { status: reply.status ?? 200 }));
});
const held = () => new Promise<never>(() => {});
const requests = () => fetchMock.mock.calls.map(([url]) => url).filter((url) => url.startsWith("/api/library"));
const lastRequest = () => requests().at(-1);

function mount(path: string) {
  const history = createMemoryHistory({ initialEntries: [path] });
  const app = createApp(history);
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return history;
}

const heading = () => screen.getByRole("heading", { level: 1, name: "Index" });
const current = () =>
  within(screen.getByRole("navigation", { name: "Index sections" }))
    .getAllByRole("link")
    .filter((link) => link.hasAttribute("aria-current"))
    .map((link) => link.textContent);
const clearButtons = () => screen.getAllByRole("button", { name: "Clear filters" });

beforeEach(() => {
  vi.stubGlobal("fetch", fetchMock);
  fetchMock.mockClear();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  list = (url) => ({ body: url.pathname.endsWith("documents") ? page([doc()]) : page([node()], { total: 220, next: "c2" }) });
  entry = () => ({ status: 404, body: {} });
});

const sections = [
  { name: "Pages", base: "/library", api: "/api/library/nodes", row: "Marta Vega", loading: "Loading pages", failed: "Could not load pages.", empty: /No pages yet/, filtered: "type=Place", none: "No pages of this type.", end: "No more pages.", control: "Type", value: "Place", count: "1 page", item: () => node() },
  { name: "Documents", base: "/library?view=documents", api: "/api/library/documents", row: "2026-09-14 Journal", loading: "Loading documents", failed: "Could not load documents.", empty: /No documents yet/, filtered: "kind=journal", none: "No documents match these filters.", end: "No more documents.", control: "Kind", value: "journal", count: "1 document", item: () => doc() },
];
const withQuery = (base: string, query: string) => `${base}${base.includes("?") ? "&" : "?"}${query}`;

describe.each(sections)("Index $name", (s) => {
  it("lists rows, with no focus on mount", async () => {
    mount(s.base);
    expect(await screen.findByRole("link", { name: s.row })).toBeInTheDocument();
    expect(heading()).not.toHaveFocus();
  });

  it("loading", async () => {
    list = held;
    mount(s.base);
    expect(await screen.findByRole("status", { name: s.loading })).toBeInTheDocument();
  });

  it("drops old rows and count while a new filter loads", async () => {
    list = () => ({ body: page([s.item() as never]) });
    mount(s.base);
    await screen.findByText(s.count);
    list = held;
    await userEvent.selectOptions(screen.getByLabelText(s.control), s.value);
    expect(await screen.findByRole("status", { name: s.loading })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: s.row })).toBeNull();
    expect(screen.queryByText(s.count)).toBeNull();
  });

  it("empty", async () => {
    list = () => ({ body: page([]) });
    mount(s.base);
    expect(await screen.findByText(s.empty)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();
  });

  it.each([0, 1])("filtered empty: Clear filters button %i", async (which) => {
    list = (url) => ({ body: page(url.search ? [] : [s.item() as never]) });
    const history = mount(withQuery(s.base, `${s.filtered}&sort=oldest`));
    await screen.findByText(s.none);
    expect(clearButtons()).toHaveLength(2);
    await userEvent.click(clearButtons()[which]!);
    expect(await screen.findByRole("link", { name: s.row })).toBeInTheDocument();
    expect(history.location.href).toBe(s.base);
    expect(heading()).toHaveFocus();
  });

  it("past the end offers the first page", async () => {
    list = (url) => ({ body: page(url.searchParams.has("after") ? [] : [s.item() as never]) });
    mount(withQuery(s.base, "after=zz"));
    expect(await screen.findByText(s.end)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Back to the first page" }));
    expect(await screen.findByRole("link", { name: s.row })).toBeInTheDocument();
    expect(heading()).toHaveFocus();
  });

  it("400 shows the stale link copy without Retry and returns to the first page", async () => {
    list = (url) => (url.searchParams.has("after") ? { status: 400, body: {} } : { body: page([s.item() as never]) });
    mount(withQuery(s.base, "after=bad"));
    expect(await screen.findByText("This page link is no longer valid.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Back to the first page" }));
    expect(await screen.findByRole("link", { name: s.row })).toBeInTheDocument();
    expect(heading()).toHaveFocus();
  });

  it("500 retries", async () => {
    list = () => ({ status: 500, body: {} });
    mount(s.base);
    expect(await screen.findByRole("alert", {}, { timeout: 4000 })).toHaveTextContent(s.failed);
    list = () => ({ body: page([s.item() as never]) });
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: s.row })).toBeInTheDocument();
  });

  it("Next then Previous carry the filter and sort", async () => {
    list = (url) => ({
      body: url.searchParams.has("after")
        ? page([s.item() as never], { prev: "p1" })
        : page([s.item() as never], { next: "c2" }),
    });
    const filters = `${s.filtered}&sort=oldest`;
    const history = mount(withQuery(s.base, filters));
    const next = await screen.findByRole("link", { name: "Next" });
    const length = history.length;
    await userEvent.click(next);
    await screen.findByRole("link", { name: "Previous" });
    expect(history.length).toBe(length + 1);
    expect(heading()).toHaveFocus();
    expect(lastRequest()).toBe(`${s.api}?${new URLSearchParams(`${filters}&after=c2`)}`);
    expect(history.location.search).toContain("after=c2");
    for (const part of filters.split("&")) expect(history.location.search).toContain(part);

    (document.activeElement as HTMLElement).blur();
    await userEvent.click(screen.getByRole("link", { name: "Previous" }));
    await waitFor(() => expect(history.location.search).toContain("before=p1"));
    expect(heading()).toHaveFocus();
    expect(history.location.search).not.toContain("after");
    expect(lastRequest()).toContain("before=p1");
    for (const part of filters.split("&")) {
      expect(lastRequest()).toContain(part);
      expect(history.location.search).toContain(part);
    }
  });

  it.each(["", "filtered", "after=c2"])("marks one section link: %s", async (query) => {
    const extra = query === "filtered" ? s.filtered : query;
    mount(extra ? withQuery(s.base, extra) : s.base);
    await screen.findByRole("link", { name: s.row });
    expect(current()).toEqual([s.name]);
  });
});

describe("Index", () => {
  it("counts pages in a status line that stays mounted", async () => {
    let release: () => void = () => {};
    fetchMock.mockImplementationOnce(
      () => new Promise<Response>((resolve) => (release = () => resolve(new Response(JSON.stringify(page([node()], { total: 220 })))))),
    );
    mount("/library");
    await screen.findByRole("status", { name: "Loading pages" });
    const status = document.querySelector('p[role="status"]')!;
    expect(status).toBeEmptyDOMElement();
    await act(async () => release());
    await waitFor(() => expect(status).toHaveTextContent("220 pages"));
    expect(status).toBeInTheDocument();
  });

  it("documents rows carry the preview language", async () => {
    mount("/library?view=documents");
    expect(await screen.findByRole("link", { name: "2026-09-14 Journal" })).toHaveAttribute("href", "/docs/x4b8tq");
    expect(screen.getByText("Hoy el horno estaba frio.")).toHaveAttribute("lang", "es");
    expect(screen.getByText("1 document")).toHaveAttribute("role", "status");
  });

  it("does not call a pending type empty", async () => {
    list = () => ({ body: page([]) });
    mount("/library?type=Place");
    await screen.findByText("No pages of this type.");
    list = held;
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Theme");
    expect(await screen.findByRole("status", { name: "Loading pages" })).toBeInTheDocument();
    expect(screen.queryByText("No pages of this type.")).toBeNull();
  });

  it("does not send unknown or foreign URL keys", async () => {
    mount("/library?view=documents&type=Person&bogus=1");
    await screen.findByRole("link", { name: "2026-09-14 Journal" });
    expect(requests()).toEqual(["/api/library/documents"]);
  });

  it("a filter change replaces the entry and drops the cursor", async () => {
    const history = mount("/library");
    await userEvent.click(await screen.findByRole("link", { name: "Next" }));
    await waitFor(() => expect(history.location.search).toContain("after=c2"));
    const length = history.length;
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Place");
    await waitFor(() => expect(history.location.search).toBe("?type=Place"));
    expect(history.length).toBe(length);
  });

  it("mounting a full URL restores every control", async () => {
    mount("/library?view=documents&kind=journal&author=agent&from=2026-01-01&to=2026-02-01&sort=oldest");
    await screen.findByRole("link", { name: "2026-09-14 Journal" });
    expect(screen.getByLabelText("Kind")).toHaveValue("journal");
    expect(screen.getByLabelText("Written by")).toHaveValue("agent");
    expect(screen.getByLabelText("From")).toHaveValue("2026-01-01");
    expect(screen.getByLabelText("To")).toHaveValue("2026-02-01");
    expect(screen.getByLabelText("Sort")).toHaveValue("oldest");
  });
});

const detail = { handle: "n:7kq2m9", name: "Marta Vega", node_type: "Person", summary: "Potter.", aliases: [], links: [], redirected_from: null };
const reader = { handle: "d:x4b8tq", date: "2026-09-14", kind: "journal", lang: "es", author: "user", client: "cli", text: "Un texto.", nodes: [], original: null, occurred_at: "2026-09-14", saved_at: 0 };
const answers = (url: URL): Reply => {
  if (url.pathname.startsWith("/api/docs")) return { body: reader };
  if (url.pathname.endsWith("/documents") || url.pathname.endsWith("/history")) return { body: page([]) };
  return { body: detail };
};

describe("Index return", () => {
  it.each([
    ["/library?type=Person&after=c2", "Marta Vega", "Type", "Person"],
    ["/library?view=documents&kind=journal&after=c2", "2026-09-14 Journal", "Kind", "journal"],
  ])("Back from an entry restores %s", async (path, row, control, value) => {
    entry = answers;
    const history = mount(path);
    await userEvent.click(await screen.findByRole("link", { name: row }));
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Index" })).toBeNull());
    await screen.findByRole("heading", { level: 1 });
    act(() => history.back());
    expect(await screen.findByRole("link", { name: row })).toBeInTheDocument();
    expect(history.location.href).toBe(path);
    expect(screen.getByLabelText(control)).toHaveValue(value);
    expect(heading()).not.toHaveFocus();
  });

  it("a forgotten page is not shown from cache on Back", async () => {
    entry = () => ({ status: 410, body: { error: "forgotten" } });
    const history = mount("/library");
    await userEvent.click(await screen.findByRole("link", { name: "Marta Vega" }));
    await screen.findByRole("heading", { level: 1, name: "Forgotten" });
    list = held;
    act(() => history.back());
    expect(await screen.findByRole("status", { name: "Loading pages" })).toBeInTheDocument();
    expect(screen.queryByText("Marta Vega")).toBeNull();
  });
});
