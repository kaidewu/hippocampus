import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { ActivityEntry, ActivityPage, ActivitySubject } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));
vi.mock("../components/LocalMap", () => ({ LocalMap: () => null }));

const CONV = "0b8f1c7e-1111-4222-8333-444455556666";
const START = "/activity?op=create&device=d1";
const AT = new Date(2026, 2, 2, 9, 0).getTime();

const row = (subject: ActivitySubject | null, over: Partial<ActivityEntry> = {}): ActivityEntry =>
  ({ at: AT, device: "d1", client: null, entity: "node", op: "create", forgotten: false, subject, ...over });
const ref = (handle: string, name: string) => ({ handle, name, node_type: "Person" as const });
const ENTITY = row({ kind: "node", node: ref("n:abc123", "Alder") });
const DOCUMENT = row({ kind: "document", document: { handle: "d:doc111", date: "2026-03-01", kind: "journal" } }, { entity: "document" });
const CONVERSATION = row({ kind: "conversation", id: CONV }, { entity: "conversation" });
const OLDER = row({ kind: "node", node: ref("n:bea777", "Bea") }, { at: AT - 86_400_000 });
const page = (items: ActivityEntry[], next: string | null = null): ActivityPage => ({ items, next });

const node = { ...ref("n:abc123", "Alder"), summary: "Invented neighbour", aliases: [], links: [], redirected_from: null };
const document_ = { handle: "d:doc111", date: "2026-03-01", kind: "journal", lang: "en", author: "user", client: "cli", text: "Invented entry text.", nodes: [], original: null, occurred_at: "2026-03-01", saved_at: 0 };
const conversation = { id: CONV, external_id: "s1", title: "Invented talk", client: "cli", project: null, started_at: null, ended_at: null, msg_count: 0, transcript: { preamble: "Invented words.", turns: [] } };

let activity: (params: URLSearchParams) => unknown;
let reference: (path: string) => unknown;
const activityCalls = () => api.apiFetch.mock.calls.map(([p]) => String(p)).filter((p) => /^\/api\/activity(\?|$)/.test(p));

function standardReference(path: string): unknown {
  if (path.includes("/documents")) return { items: [], total: 0, next: null, prev: null };
  if (path.includes("/history")) return { items: [], next: null };
  if (path.startsWith("/api/docs/")) return document_;
  if (path.startsWith("/api/conversations/")) return conversation;
  return node;
}

function held<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function mount(path = START) {
  const history = createMemoryHistory({ initialEntries: [path] });
  const app = createApp(history);
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return { ...app, history };
}

const link = (name: string) => screen.findByRole("link", { name }, { timeout: 4000 });
const older = () => userEvent.click(screen.getByRole("button", { name: "Show older changes" }));
const FILTERS = { op: "create", device: "d1" };

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  activity = (params) => (params.has("before") ? page([OLDER]) : page([ENTITY, DOCUMENT, CONVERSATION], "cur.1"));
  reference = standardReference;
  api.apiFetch.mockImplementation(async (path: string) => {
    if (path === "/api/activity/facets") return { devices: [{ id: "d1", name: "laptop" }], clients: [] };
    const [pathname, search] = path.split("?");
    return pathname === "/api/activity" ? activity(new URLSearchParams(search)) : reference(path);
  });
});

describe("activity references", () => {
  it.each([
    ["Alder", "/nodes/abc123", "Alder"],
    ["2026-03-01 Journal", "/docs/doc111", "Invented entry text."],
    ["Captured a conversation", `/conversations/${CONV}`, "Invented talk"],
  ])("follows %s and Back restores filters and pages without refetching", async (name, pathname, shown) => {
    const { router, history } = mount();
    await link("Alder");
    await older();
    await link("Bea");
    const before = activityCalls().length;
    await userEvent.click(await link(name));
    await screen.findAllByText(shown);
    expect(router.state.location.pathname).toBe(pathname);
    act(() => history.back());
    expect(await link("Bea")).toBeInTheDocument();
    expect(router.state.location.search).toEqual(FILTERS);
    expect(activityCalls()).toHaveLength(before);
  });

  it.each([
    ["Alder", ENTITY, "Entity created"],
    ["2026-03-01 Journal", DOCUMENT, "Document created"],
    ["Captured a conversation", CONVERSATION, "Conversation created"],
  ])("erases %s after a 410", async (name, entry, gone) => {
    activity = () => page([entry]);
    const { router, history } = mount();
    const target = await link(name);
    reference = (path) => (/\/(documents|history)/.test(path) ? standardReference(path) : Promise.reject(new ApiError(410, null)));
    await userEvent.click(target);
    await screen.findByRole("heading", { level: 1, name: "Forgotten" });
    const refetch = held<ActivityPage>();
    activity = () => refetch.promise;
    act(() => history.back());
    await screen.findByRole("status", { name: "Loading activity" });
    expect(screen.queryByText(name)).toBeNull();
    await act(async () => refetch.resolve(page([{ ...entry, forgotten: true, subject: null }])));
    expect(await screen.findByText(gone)).toBeInTheDocument();
    expect(screen.getByText("content erased")).toBeInTheDocument();
    expect(screen.queryByRole("link", { name })).toBeNull();
    expect(router.state.location.search).toEqual(FILTERS);
  });

  it("gives forgotten rows no name and no link", async () => {
    activity = () => page([
      row(null, { entity: "document", op: "redact", forgotten: true }),
      row(null, { forgotten: true }),
      row({ kind: "link", edge_type: "friend_of", src: ref("n:abc123", "Alder"), dst: null }, { entity: "edge" }),
    ]);
    mount();
    expect(await screen.findByText("Document forgotten")).toBeInTheDocument();
    expect(screen.getByText("Entity created")).toBeInTheDocument();
    expect(screen.getByText(/a forgotten entity/).textContent).toBe("Linked Alder friend of a forgotten entity");
    const rows = document.querySelectorAll(".activity-rows a");
    expect([...rows].map((a) => a.textContent)).toEqual(["Alder"]);
  });

  it("sends the filters with before, keeps rows on failure and appends on Retry", { timeout: 8000 }, async () => {
    let failing = true;
    activity = (params) => {
      if (!params.has("before")) return page([ENTITY], "cur.1");
      return failing ? Promise.reject(new ApiError(500, null)) : page([OLDER]);
    };
    mount();
    await link("Alder");
    await older();
    const retry = await screen.findByRole("button", { name: "Retry" }, { timeout: 4000 });
    expect(screen.getByRole("link", { name: "Alder" })).toBeInTheDocument();
    failing = false;
    await userEvent.click(retry);
    expect(await link("Bea")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Alder" })).toBeInTheDocument();
    const sent = new URLSearchParams(activityCalls().at(-1)?.split("?")[1]);
    expect(Object.fromEntries(sent)).toEqual({ ...FILTERS, before: "cur.1" });
  });

  it.each([
    ["/activity", /Nothing saved yet/],
    [START, /No changes match these filters/],
  ])("shows the empty state at %s", async (path, text) => {
    activity = () => page([]);
    mount(path);
    expect(await screen.findByText(text)).toBeInTheDocument();
  });

  it("retries a failed first page", { timeout: 8000 }, async () => {
    activity = () => Promise.reject(new ApiError(500, null));
    mount();
    const retry = await screen.findByRole("button", { name: "Retry" }, { timeout: 4000 });
    activity = () => page([ENTITY]);
    await userEvent.click(retry);
    await waitFor(() => expect(screen.getByRole("link", { name: "Alder" })).toBeInTheDocument());
  });
});
