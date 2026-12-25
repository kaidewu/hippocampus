import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { EntityRef, ListPage, TimelineMemory } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const SAVED = new Date(2026, 6, 5, 12).getTime();
const memory = (key: string, occurred_at: string | null, preview: string): TimelineMemory =>
  ({ handle: `d:${key}`, occurred_at, saved_at: SAVED, kind: "journal", author: "user", client: "notes-app", lang: "en", preview });
const MARCH = [memory("aaa222", "2025-03-14", "Invented kite day."), memory("bbb222", "2025-03", "Invented rain week.")];

const PAGES: EntityRef[] = [
  { handle: "n:ppp222", name: "Bea", node_type: "Person" },
  { handle: "n:qqq222", name: "Bea", node_type: "Person" },
  { handle: "n:ccc222", name: "Cedar", node_type: "Place" },
];

const list = (items: TimelineMemory[], extra: Partial<ListPage<TimelineMemory>> = {}): ListPage<TimelineMemory> =>
  ({ items, total: items.length, next: null, prev: null, ...extra });

type Answer = (path: string) => Promise<unknown>;
let periods: Answer;
let memories: Answer;
let choices: Answer;
let article: Answer;
let source: Answer;
const fail = (status = 500) => Promise.reject(new ApiError(status, null));
const calls = () => api.apiFetch.mock.calls.map(([p]) => String(p));
const count = (part: string) => calls().filter((c) => c.includes(part)).length;

function mount(path = "/timeline") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}
type App = ReturnType<typeof mount>;

const wait = { timeout: 5000 };
const link = (name: string | RegExp) => screen.findByRole("link", { name }, wait);
const text = (value: string | RegExp) => screen.findByText(value, {}, wait);
const level = (name: string) => screen.findByRole("heading", { level: 2, name }, wait);
const select = (name: string) => screen.findByRole("combobox", { name }, wait);
const button = (name: string) => screen.findByRole("button", { name }, wait);
const where = (app: App) => app.router.state.location.href;
const goBack = (app: App) => act(() => app.router.history.back());

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  periods = async (path) => ({
    periods: path.includes("year=")
      ? [{ period: "2025-03", total: 2 }, { period: "2025", total: 1 }]
      : [{ period: "2025", total: 3 }, { period: "undated", total: 1 }],
  });
  memories = async () => list(MARCH);
  choices = async () => ({ pages: PAGES });
  article = async () => ({ handle: "n:abc234", name: "Alder", node_type: "Theme", summary: null, aliases: [], links: [], redirected_from: null });
  source = async () => ({ handle: "d:aaa222", date: "2025-03-14", occurred_at: "2025-03-14", saved_at: SAVED, kind: "journal", lang: "en", author: "user", client: "notes-app", text: "Invented source text.", nodes: [], original: null });
  api.apiFetch.mockImplementation(async (path: string) => {
    if (path.startsWith("/api/timeline/periods")) return periods(path);
    if (path.startsWith("/api/timeline/memories")) return memories(path);
    if (path.startsWith("/api/timeline/choices")) return choices(path);
    if (path.startsWith("/api/docs/")) return source(path);
    if (path === "/api/nodes/abc234") return article(path);
    throw new ApiError(404, null);
  });
});

describe("memory timeline route", () => {
  it("reads nothing until it is opened, then one level at a time", async () => {
    const app = mount("/");
    const nav = await screen.findByRole("navigation", { name: "Explore" });
    await userEvent.click(within(nav).getByRole("button", { name: "More" }));
    expect(calls()).toEqual([]);
    await userEvent.click(within(nav).getByRole("link", { name: "Memory Timeline", hidden: true }));
    await link("2025, 3 memories");
    await waitFor(() => expect(calls().sort()).toEqual(["/api/timeline/choices", "/api/timeline/periods"]));
    await userEvent.click(await link("2025, 3 memories"));
    await link("March 2025, 2 memories");
    expect(calls()).toHaveLength(3);
    expect(count("/periods?year=2025")).toBe(1);
    await userEvent.click(await link("March 2025, 2 memories"));
    await text("Invented kite day.");
    expect(count("/memories?period=2025-03")).toBe(1);
    expect(calls()).toHaveLength(4);
    expect(where(app)).toBe("/timeline?period=2025-03");
  });

  it("words every level", async () => {
    mount();
    expect(await level("All years")).toBeInTheDocument();
    await text("Nobody recorded when these happened. They are listed by the day they were saved.");
    expect(screen.getByRole("heading", { level: 3, name: "No date recorded" })).toBeInTheDocument();
    expect(await link("No date recorded, 1 memory")).toHaveAttribute("href", "/timeline?period=undated");
    await userEvent.click(await link("2025, 3 memories"));
    await link("2025, month not recorded, 1 memory");
    const path = screen.getByRole("navigation", { name: "Timeline zoom" });
    expect(path).toHaveTextContent("All years2025");
    expect(within(path).getByText("2025")).toHaveAttribute("aria-current", "step");
    await userEvent.click(await link("March 2025, 2 memories"));
    await level("March 2025");
    await screen.findByRole("heading", { level: 3, name: "14 March 2025" }, wait);
    expect(screen.getByRole("heading", { level: 3, name: "March 2025, day not recorded" })).toBeInTheDocument();
    const entry = (await text("Invented kite day.")).closest("li")!;
    expect(within(entry).getByRole("link", { name: "Journal, 14 March 2025" })).toHaveAttribute("href", "/docs/aaa222");
    for (const part of ["Saved 2026-07-05", "In my words", "English", "Saved from notes-app", "d:aaa222"]) expect(entry).toHaveTextContent(part);
    expect(screen.getByRole("status")).toHaveTextContent("2 memories");
  });

  it("gives undated memories no date headings and no save day in place of a date", async () => {
    memories = async () => list([memory("ddd222", null, "Invented undated."), { ...memory("eee222", "soon", "Invented odd."), author: "agent" }]);
    mount("/timeline?period=undated");
    await level("No date recorded");
    const entry = (await text("Invented undated.")).closest("li")!;
    expect(within(entry).getByRole("link", { name: "Journal, no date recorded" })).toBeInTheDocument();
    expect(entry.textContent!.match(/2026-07-05/g)).toHaveLength(1);
    expect(entry).toHaveTextContent("Saved 2026-07-05");
    expect(screen.queryByRole("heading", { level: 3 })).toBeNull();
    expect((await text("Invented odd.")).closest("li")).toHaveTextContent("Journal, Date recorded as “soon”");
  });

  it("says month not recorded under a bare year", async () => {
    memories = async () => list([memory("fff222", "2025", "Invented bare year.")]);
    mount("/timeline?period=2025");
    await level("2025, month not recorded");
    expect(await screen.findByRole("heading", { level: 3, name: "2025, month not recorded" }, wait)).toBeInTheDocument();
    expect(screen.getByRole("navigation", { name: "Timeline zoom" })).toHaveTextContent("All years2025Month not recorded");
  });

  it.each([
    ["/timeline", "No memories recorded yet."],
    ["/timeline?node=abc234", "No memories are linked to this page yet."],
    ["/timeline?person=ppp222", "No memories match these filters."],
  ])("says when %s has nothing", async (path, message) => {
    periods = async () => ({ periods: [] });
    mount(path);
    await text(message);
    expect(screen.queryAllByRole("button", { name: "Clear filters" })).toHaveLength(path.includes("person") ? 1 : 0);
  });

  it("says when nothing is dated", async () => {
    periods = async () => ({ periods: [{ period: "undated", total: 4 }] });
    mount();
    await text("No memory here has a date yet.");
    await link("No date recorded, 4 memories");
  });

  it("shows a failed read over cached rows, and recovers on Retry", async () => {
    const app = mount();
    await link("2025, 3 memories");
    const good = periods;
    periods = () => fail();
    await act(() => app.queryClient.invalidateQueries({ queryKey: ["timeline", "periods"] }));
    await text("Could not load the timeline.");
    expect(screen.queryByRole("link", { name: "2025, 3 memories" })).toBeNull();
    periods = good;
    await userEvent.click(await button("Retry"));
    await link("2025, 3 memories");
  });

  it("shows a failed page of memories over cached rows", async () => {
    const app = mount("/timeline?period=2025-03");
    await text("Invented kite day.");
    memories = () => fail();
    await act(() => app.queryClient.invalidateQueries({ queryKey: ["timeline", "memories"] }));
    await text("Could not load the timeline.");
    expect(screen.queryByText("Invented kite day.")).toBeNull();
  });

  it("never shows the old rows while a new zoom loads", async () => {
    mount("/timeline?period=2025-03");
    await text("Invented kite day.");
    memories = () => new Promise(() => {});
    await userEvent.selectOptions(await select("Place"), "ccc222");
    await screen.findByRole("status", { name: "Loading the timeline" }, wait);
    expect(screen.queryByText("Invented kite day.")).toBeNull();
  });

  it("keeps the timeline usable when the filters fail", async () => {
    choices = () => fail();
    mount();
    await text("Could not load the filters.");
    await userEvent.click(await link("2025, 3 memories"));
    await link("March 2025, 2 memories");
    choices = async () => ({ pages: PAGES });
    await userEvent.click(await button("Retry"));
    await select("Person");
  });

  it("offers four filters, with the handle only when names repeat", async () => {
    mount("/timeline?theme=ttt222");
    const person = await select("Person");
    await within(person).findByRole("option", { name: "Bea (n:ppp222)" });
    expect(within(person).getByRole("option", { name: "Bea (n:qqq222)" })).toBeInTheDocument();
    expect(within(await select("Place")).getByRole("option", { name: "Cedar" })).toBeInTheDocument();
    expect(within(await select("Emotion")).getAllByRole("option").map((o) => o.textContent)).toEqual(["Any"]);
    expect(await select("Theme")).toHaveDisplayValue("Page no longer listed");
    await userEvent.click(await button("Clear filters"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull());
  });

  it("keeps the period on a filter change, drops the cursor and adds no Back step", async () => {
    const app = mount("/timeline");
    await userEvent.click(await link("2025, 3 memories"));
    memories = async (path) => list(MARCH, path.includes("after=") ? { prev: "p1" } : { next: "n1" });
    await userEvent.click(await link("March 2025, 2 memories"));
    await userEvent.click(await link("Next"));
    await waitFor(() => expect(where(app)).toContain("after=n1"));
    await userEvent.selectOptions(await select("Person"), "ppp222");
    await waitFor(() => expect(where(app)).toContain("person=ppp222"));
    expect(where(app)).toContain("period=2025-03");
    expect(where(app)).not.toContain("after=");
    goBack(app);
    await waitFor(() => expect(where(app)).toBe("/timeline?period=2025-03"));
  });

  it("zooms in and out with Tab and Enter, focusing the level heading", async () => {
    mount();
    const press = async (name: string) => {
      const target = await link(name);
      for (let i = 0; i < 30 && document.activeElement !== target; i++) await userEvent.tab();
      expect(target).toHaveFocus();
      await userEvent.keyboard("{Enter}");
    };
    await press("2025, 3 memories");
    await waitFor(async () => expect(await level("2025")).toHaveFocus());
    await press("March 2025, 2 memories");
    await waitFor(async () => expect(await level("March 2025")).toHaveFocus());
    await press("2025");
    await waitFor(async () => expect(await level("2025")).toHaveFocus());
    await press("All years");
    await waitFor(async () => expect(await level("All years")).toHaveFocus());
  });

  it("returns from a source to the same page, rows and filters, then steps back", async () => {
    memories = async (path) =>
      path.includes("after=") ? list([MARCH[0]!], { prev: "p1", total: 3 }) : list([MARCH[1]!], { next: "n1", total: 3 });
    const app = mount("/timeline?node=abc234");
    await userEvent.click(await link("2025, 3 memories"));
    await userEvent.click(await link("March 2025, 2 memories"));
    await userEvent.selectOptions(await select("Person"), "ppp222");
    await userEvent.selectOptions(await select("Place"), "ccc222");
    await link("Alder");
    await userEvent.click(await link("Next"));
    await text("Invented kite day.");
    const second = where(app);
    await userEvent.click(await link("Journal, 14 March 2025"));
    await text("Invented source text.");
    goBack(app);
    await text("Invented kite day.");
    expect(where(app)).toBe(second);
    expect(await select("Person")).toHaveValue("ppp222");
    expect(await select("Place")).toHaveValue("ccc222");
    goBack(app);
    await text("Invented rain week.");
    expect(where(app)).not.toContain("after=");
    goBack(app);
    await link("March 2025, 2 memories");
    expect(where(app)).toContain("node=abc234");
  });

  it("keeps the article and filters in every zoom and in the way out", async () => {
    mount("/timeline?node=abc234&person=ppp222&year=2025");
    expect(await link("March 2025, 2 memories")).toHaveAttribute("href", "/timeline?node=abc234&person=ppp222&period=2025-03");
    expect(await link("All years")).toHaveAttribute("href", "/timeline?node=abc234&person=ppp222");
    expect(await link("Alder")).toHaveAttribute("href", "/nodes/abc234");
    expect(await link("Show the whole wiki")).toHaveAttribute("href", "/timeline?person=ppp222&year=2025");
    await userEvent.click(await link("March 2025, 2 memories"));
    await level("March 2025");
    expect(await link("2025")).toHaveAttribute("href", "/timeline?node=abc234&person=ppp222&year=2025");
  });

  it("drops a memory found forgotten in the reader before Back", async () => {
    const app = mount("/timeline?period=2025-03");
    await text("Invented kite day.");
    source = () => fail(410);
    await userEvent.click(await link("Journal, 14 March 2025"));
    await text("Forgotten");
    memories = () => new Promise(() => {});
    goBack(app);
    await screen.findByRole("status", { name: "Loading the timeline" }, wait);
    expect(screen.queryByText("Invented kite day.")).toBeNull();
  });

  it("shows the article's tombstone and no memories", async () => {
    article = () => fail(410);
    periods = () => fail(410);
    choices = () => fail(410);
    mount("/timeline?node=abc234");
    await text("This entity was forgotten. Its content has been erased.");
    expect(screen.queryByRole("heading", { level: 2 })).toBeNull();
  });

  it("finds out that a cached article is gone", async () => {
    const app = mount("/timeline?node=abc234");
    await link("2025, 3 memories");
    article = () => fail(410);
    periods = () => fail(410);
    await userEvent.click(await link("2025, 3 memories"));
    await text("This entity was forgotten. Its content has been erased.");
    expect(where(app)).toContain("year=2025");
  });

  it("tells a gone filter from a gone article, and keeps the article", async () => {
    const good = periods;
    periods = (path) => (path.includes("person=") ? fail(410) : good(path));
    const app = mount("/timeline?node=abc234&person=ppp222");
    await text("A page in these filters is no longer available.");
    await link("Alder");
    expect(screen.queryByText("This entity was forgotten. Its content has been erased.")).toBeNull();
    expect(count("/periods")).toBe(1);
    expect(count("/api/nodes/abc234")).toBeLessThanOrEqual(2);
    await userEvent.click(await button("Clear filters"));
    await link("2025, 3 memories");
    expect(where(app)).toBe("/timeline?node=abc234");
  });

  it("reports a gone filter page, without looping, and recovers", async () => {
    const good = periods;
    periods = (path) => (path.includes("person=") ? fail(410) : good(path));
    mount("/timeline?person=ppp222");
    await text("A page in these filters is no longer available.");
    await waitFor(() => expect(count("/choices")).toBe(2));
    expect(count("/periods")).toBe(1);
    expect(screen.getAllByRole("button", { name: "Clear filters" })).toHaveLength(1);
    await userEvent.click(await button("Clear filters"));
    await link("2025, 3 memories");
  });
});
