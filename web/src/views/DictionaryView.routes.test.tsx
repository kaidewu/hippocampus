import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "../api/client";
import { createApp } from "../router";
import type { LibraryDoc, ListPage, NodeDetail, SearchNode } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const entry = (key: string, name: string, over: Partial<SearchNode> = {}): SearchNode =>
  ({ handle: `n:${key}`, name, node_type: "Term", aliases: ["Sprig"], summary: `${name} means an invented thing.`, ...over });
const ENTRIES = [
  entry("aaa111", "Vessaday"),
  entry("bbb222", "Quillfen", { node_type: "Person", summary: null }),
  entry("ccc333", "Orrin Hollow", { node_type: "Place", aliases: [], summary: "  " }),
];

const link = (key: string, name: string): NodeDetail["links"][number] =>
  ({ dir: "out", edge_type: "related_to", other_handle: `n:${key}`, other_name: name, other_type: "Theme", note: null });
const node = (e: SearchNode, links: NodeDetail["links"] = []): NodeDetail =>
  ({ handle: e.handle, name: e.name, node_type: e.node_type, summary: e.summary, aliases: e.aliases, links, redirected_from: null });
const doc = (n: number, author: LibraryDoc["author"] = "user"): LibraryDoc =>
  ({ handle: `d:doc${n}`, date: `2026-03-0${n}`, kind: "journal", author, client: "notes-app", lang: "en", preview: `Invented line ${n}.` });

const list = <T,>(items: T[], total = items.length): ListPage<T> => ({ items, total, next: null, prev: null });

let dictionary: (path: string) => Promise<ListPage<SearchNode>>;
let nodes: (key: string) => Promise<NodeDetail>;
let examples: (key: string) => Promise<ListPage<LibraryDoc>>;
let source: () => Promise<unknown>;
const calls = () => api.apiFetch.mock.calls.map(([p]) => String(p));
const fail = (status = 500) => Promise.reject(new ApiError(status, null));

function mount(path = "/dictionary") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

const wait = { timeout: 5000 };
const find = (name: string | RegExp) => screen.findByRole("link", { name }, wait);
const toggle = (name: string) => screen.findByRole("button", { name: `Related pages and examples for ${name}` }, wait);
const region = (name: string) => screen.findByRole("region", { name }, wait);
const field = () => screen.findByRole("textbox", { name: "Find a term or alias" }, wait);
const item = async (name: string) => (await find(name)).closest("li")!;
const where = (app: ReturnType<typeof mount>) => app.router.state.location.href;

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  dictionary = async () => list(ENTRIES);
  nodes = async (key) => node(ENTRIES.find((e) => e.handle === `n:${key}`)!, [link("rel111", "Harbor walks")]);
  examples = async () => list([doc(1), doc(2, "agent")]);
  source = () => fail(404);
  api.apiFetch.mockImplementation(async (path: string) => {
    if (path.startsWith("/api/dictionary")) return dictionary(path);
    if (path.startsWith("/api/docs/")) return source();
    const match = /^\/api\/nodes\/([^/]+)(\/documents)?(\?author=user|\?author=agent|\/history)?$/.exec(path);
    if (match?.[3] === "/history") return { items: [], next: null };
    if (match) return match[2] ? examples(match[1]!) : nodes(match[1]!);
    throw new ApiError(404, null);
  });
});

describe("personal dictionary route", () => {
  it("loads nothing until it is opened from More, and nothing while typing", async () => {
    mount("/");
    const nav = await screen.findByRole("navigation", { name: "Explore" });
    await userEvent.click(within(nav).getByRole("button", { name: "More" }));
    expect(calls()).toEqual([]);
    await userEvent.click(within(nav).getByRole("link", { name: "Personal Dictionary", hidden: true }));
    await find("Vessaday");
    expect(calls()).toEqual(["/api/dictionary"]);
    await userEvent.type(await field(), "ves");
    expect(calls()).toEqual(["/api/dictionary"]);
  });

  it("keeps entries that share an alias apart", async () => {
    mount();
    const first = await item("Vessaday");
    const second = await item("Quillfen");
    expect(first).toHaveTextContent("Term");
    expect(first).toHaveTextContent("n:aaa111");
    expect(first).toHaveTextContent("Vessaday means an invented thing.");
    expect(second).toHaveTextContent("Person");
    expect(second).toHaveTextContent("n:bbb222");
    for (const own of [first, second]) expect(own).toHaveTextContent("Also known asSprig");
    expect(await find("Vessaday")).toHaveAttribute("href", "/nodes/aaa111");
    expect(await find("Quillfen")).toHaveAttribute("href", "/nodes/bbb222");
    expect(screen.getByRole("status")).toHaveTextContent("3 entries");
  });

  it("says when a meaning or alias is absent", async () => {
    mount();
    expect(await item("Quillfen")).toHaveTextContent("No meaning recorded.");
    const bare = await item("Orrin Hollow");
    expect(bare).toHaveTextContent("No meaning recorded.");
    expect(bare).not.toHaveTextContent("Also known as");
    expect(screen.getByRole("main")).not.toHaveTextContent("—");
  });

  it("looks up on Enter, keeps focus, follows Back and shows all again", async () => {
    dictionary = async (path) => (path.includes("q=") ? list([ENTRIES[0]!]) : list(ENTRIES));
    const app = mount();
    const input = await field();
    await userEvent.type(input, "  Sprig {Enter}");
    await waitFor(() => expect(where(app)).toBe("/dictionary?q=Sprig"));
    expect(input).toHaveFocus();
    expect(input).toHaveValue("Sprig");
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("1 match"));
    const before = calls().length;
    await userEvent.type(input, "{Enter}");
    expect(calls()).toHaveLength(before);
    act(() => app.router.history.back());
    await waitFor(() => expect(input).toHaveValue(""));
    act(() => app.router.history.forward());
    await waitFor(() => expect(input).toHaveValue("Sprig"));
    await userEvent.click(screen.getByRole("button", { name: "Show all entries" }));
    await waitFor(() => expect(where(app)).toBe("/dictionary"));
    expect(input).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Show all entries" })).toBeNull();
    await userEvent.type(input, "Sprig{Enter}");
    await userEvent.clear(input);
    await userEvent.type(input, "{Enter}");
    await waitFor(() => expect(where(app)).toBe("/dictionary"));
  });

  it("says when nothing is recorded", async () => {
    dictionary = async () => list([]);
    mount();
    expect(await screen.findByText("No terms or aliases recorded yet. Agents add them when they learn how you say things.")).toBeInTheDocument();
  });

  it("says when nothing matches, without a second way to clear", async () => {
    dictionary = async () => list([]);
    mount("/dictionary?q=zzz");
    expect(await screen.findByText("Nothing here matches “zzz”. Check the spelling, or use the search above for all pages.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent("0 matches");
  });

  it("offers the first page for a bad page link", async () => {
    dictionary = async (path) => (path.includes("after=") ? fail(400) : list(ENTRIES));
    const app = mount("/dictionary?after=bad");
    await userEvent.click(await screen.findByRole("button", { name: "Back to the first page" }, wait));
    await find("Vessaday");
    expect(where(app)).toBe("/dictionary");
  });

  it("shows a failed read instead of cached rows, and retries", async () => {
    const app = mount();
    await find("Vessaday");
    dictionary = () => fail();
    await act(() => app.queryClient.invalidateQueries({ queryKey: ["dictionary"] }));
    const alert = await screen.findByRole("alert", undefined, wait);
    expect(alert).toHaveTextContent("Could not load the dictionary.");
    expect(screen.queryByRole("link", { name: "Vessaday" })).toBeNull();
    dictionary = async () => list(ENTRIES);
    await userEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await find("Vessaday")).toBeInTheDocument();
  });

  it("turns the page without the open entry", async () => {
    dictionary = async () => ({ items: ENTRIES, total: 70, next: "at50", prev: null });
    mount("/dictionary?q=Sprig&entry=aaa111");
    expect((await find("Next")).getAttribute("href")).toBe("/dictionary?q=Sprig&after=at50");
  });
});

describe("open dictionary entry", () => {
  it("makes two requests, one entry at a time, and replaces history", async () => {
    const app = mount();
    const first = await toggle("Vessaday");
    expect(first).toHaveAttribute("aria-expanded", "false");
    const length = app.router.history.length;
    await userEvent.click(first);
    expect(await find("Harbor walks")).toHaveAttribute("href", "/nodes/rel111");
    await region("Documented examples");
    expect(calls().slice(1).sort()).toEqual(["/api/nodes/aaa111", "/api/nodes/aaa111/documents"]);
    expect(where(app)).toBe("/dictionary?entry=aaa111");
    await userEvent.click(await toggle("Quillfen"));
    await waitFor(() => expect(first).toHaveAttribute("aria-expanded", "false"));
    expect(screen.getAllByRole("region", { name: "Related pages" })).toHaveLength(1);
    await userEvent.click(await toggle("Quillfen"));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Related pages" })).toBeNull());
    expect(app.router.history.length).toBe(length);
  });

  it("labels who wrote each example and leaves editing out", async () => {
    mount("/dictionary?entry=aaa111");
    const own = await region("Documented examples");
    await within(own).findByText("Invented line 1.");
    expect(own).toHaveTextContent("First line of each document linked to this entry. The expression may appear further on.");
    const [mine, theirs] = within(own).getAllByRole("figure");
    expect(mine).toHaveTextContent("In my words");
    expect(theirs).toHaveTextContent("Written by an agent");
    expect(theirs).not.toHaveTextContent("In my words");
    expect(within(own).queryByRole("link", { name: /in the article/ })).toBeNull();
    const main = screen.getByRole("main");
    expect(main.querySelectorAll("input, textarea, [contenteditable]")).toHaveLength(1);
  });

  it("leaves the article's source lists unlabelled", async () => {
    mount("/nodes/aaa111");
    const figures = await screen.findAllByRole("figure", undefined, wait);
    for (const figure of figures) expect(figure).not.toHaveTextContent("In my words");
  });

  it("caps related pages and examples and names repeats apart", async () => {
    const links = Array.from({ length: 10 }, (_, i) => link(`rel${i}`, i < 2 ? "Twin" : `Page ${i}`));
    nodes = async () => node(ENTRIES[0]!, [...links, links[0]!, link("aaa111", "Vessaday")]);
    examples = async () => list([1, 2, 3, 4, 5, 6].map((n) => doc(n)), 63);
    mount("/dictionary?entry=aaa111");
    const related = await region("Related pages");
    await within(related).findByText("Page 2");
    expect(within(related).getAllByRole("listitem")).toHaveLength(8);
    expect(related).toHaveTextContent("n:rel0");
    expect(related).toHaveTextContent("n:rel1");
    expect(related).not.toHaveTextContent("n:rel2");
    expect(within(related).getByRole("link", { name: "All 10 related pages in the article" })).toHaveAttribute("href", "/nodes/aaa111");
    const own = await region("Documented examples");
    expect(await within(own).findAllByRole("figure")).toHaveLength(5);
    expect(within(own).getByRole("link", { name: "All 63 documents in the article" })).toHaveAttribute("href", "/nodes/aaa111");
  });

  it("says when there is nothing related and no example", async () => {
    nodes = async () => node(ENTRIES[0]!);
    examples = async () => list([]);
    mount("/dictionary?entry=aaa111");
    expect(await screen.findByText("No related pages recorded.", undefined, wait)).toBeInTheDocument();
    expect(await screen.findByText("No documented examples yet.", undefined, wait)).toBeInTheDocument();
    expect(screen.queryByText(/^First line of each/)).toBeNull();
  });

  it.each(["related", "examples"])("keeps the other region when %s fails", async (broken) => {
    if (broken === "related") nodes = () => fail();
    else examples = () => fail();
    mount("/dictionary?entry=aaa111");
    const alert = await screen.findByRole("alert", undefined, wait);
    expect(alert).toHaveTextContent(broken === "related" ? "Could not load related pages." : "Could not load examples.");
    if (broken === "related") expect(await screen.findByText("Invented line 1.")).toBeInTheDocument();
    else expect(await find("Harbor walks")).toBeInTheDocument();
  });

  it("requests nothing for an entry that is not on the page", async () => {
    mount("/dictionary?entry=zzz999");
    await find("Vessaday");
    expect(calls()).toEqual(["/api/dictionary"]);
    expect(screen.queryByRole("region", { name: "Related pages" })).toBeNull();
  });

  it("drops a lookup made only of marks", async () => {
    mount("/dictionary?q=%CC%81");
    await find("Vessaday");
    expect(calls()).toEqual(["/api/dictionary"]);
    expect(screen.queryByRole("button", { name: "Show all entries" })).toBeNull();
  });
});

describe("returning and forgetting", () => {
  const openSource = async () => {
    const app = mount();
    await userEvent.type(await field(), "Sprig{Enter}");
    await userEvent.click(await toggle("Vessaday"));
    const own = await region("Documented examples");
    await userEvent.click(await within(own).findByRole("link", { name: "2026-03-01 Journal" }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/docs/doc1"));
    return app;
  };

  it("restores the lookup and open entry, then leaves the lookup", async () => {
    const app = await openSource();
    act(() => app.router.history.back());
    await find("Vessaday");
    expect(where(app)).toBe("/dictionary?q=Sprig&entry=aaa111");
    expect(await toggle("Vessaday")).toHaveAttribute("aria-expanded", "true");
    expect(await field()).toHaveValue("Sprig");
    act(() => app.router.history.back());
    await waitFor(() => expect(where(app)).toBe("/dictionary"));
  });

  it("does not show a held excerpt after its source answers 410", async () => {
    source = () => fail(410);
    const app = await openSource();
    expect(await screen.findAllByText(/forgotten/i, undefined, wait)).not.toHaveLength(0);
    examples = () => new Promise(() => {});
    act(() => app.router.history.back());
    await find("Vessaday");
    await region("Documented examples");
    expect(screen.queryByText("Invented line 1.")).toBeNull();
  });

  it.each(["related", "examples"])("removes a forgotten entry reported by %s and focuses the heading", async (read) => {
    let gone = false;
    // The reload never answers, so only the page itself can hide the entry.
    dictionary = () => (gone ? new Promise(() => {}) : Promise.resolve(list(ENTRIES)));
    const forgotten = () => {
      gone = true;
      return fail(410);
    };
    if (read === "related") nodes = forgotten;
    else examples = forgotten;
    mount();
    await userEvent.click(await toggle("Vessaday"));
    await waitFor(() => expect(screen.queryByText("Vessaday", { exact: false })).toBeNull(), wait);
    expect(screen.getByRole("heading", { level: 1 })).toHaveFocus();
    expect(calls().filter((p) => p === "/api/dictionary")).toHaveLength(2);
  });

  it("hides a related page the server reported as forgotten", async () => {
    nodes = async (key) => (key === "rel111" ? fail(410) : node(ENTRIES[0]!, [link("rel111", "Harbor walks")]));
    const app = mount("/dictionary?entry=aaa111");
    await userEvent.click(await find("Harbor walks"));
    expect(await screen.findAllByText(/forgotten/i, undefined, wait)).not.toHaveLength(0);
    act(() => app.router.history.back());
    expect(await screen.findByText("No related pages recorded.", undefined, wait)).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Harbor walks" })).toBeNull();
  });

  it("goes to login when the session is gone", async () => {
    dictionary = () => {
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
      return Promise.reject(new UnauthorizedError(null));
    };
    const app = mount();
    await waitFor(() => expect(where(app)).toBe("/login?next=%2Fdictionary"));
  });
});
