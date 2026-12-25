import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { ConversationDetail, ConversationItem, ListPage } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const ID = "0b8f1c7e-1111-4222-8333-444455556666";
const TEXT = "First line about the kiln.\n  Second line, <indented> & kept.";

const item = (title: string, id = ID): ConversationItem =>
  ({ id, external_id: "sess-1", title, client: "invented-cc", project: null, started_at: null, ended_at: null, msg_count: 1 });
const listPage = (items: ConversationItem[], next: string | null = null): ListPage<ConversationItem> =>
  ({ items, total: 51, next, prev: null });
const detail: ConversationDetail = {
  ...item("Second page talk"),
  transcript: { preamble: "", turns: [{ role: "user", at: null, subagent: false, blocks: [{ type: "text", text: TEXT }] }] },
};

let answer: (path: string) => unknown;
const calls = () => api.apiFetch.mock.calls.map(([p]) => String(p));
const standard = (path: string): unknown => {
  if (path.startsWith("/api/conversations/")) return detail;
  return path.includes("after=") ? listPage([item("Second page talk")]) : listPage([item("First page talk")], "c2");
};

function held<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function mount(path = "/conversations") {
  const history = createMemoryHistory({ initialEntries: [path] });
  const app = createApp(history);
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return { ...app, history };
}

const link = (name: string) => screen.findByRole("link", { name }, { timeout: 3000 });
const h1 = (name: string) => screen.getByRole("heading", { level: 1, name });

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  answer = standard;
  api.apiFetch.mockImplementation(async (path: string) => answer(path));
});

describe("conversation routes", () => {
  it("returns to the second page after reading, with the original text", async () => {
    const { router, history } = mount();
    await userEvent.click(await link("Next"));
    await userEvent.click(await link("Second page talk"));
    await screen.findByRole("heading", { level: 1, name: "Second page talk" });
    expect(document.querySelector(".turn-text")?.textContent).toBe(TEXT);
    act(() => history.back());
    expect(await link("Second page talk")).toBeInTheDocument();
    expect(router.state.location.search).toEqual({ after: "c2" });
  });

  it("shows a skeleton, not the old rows, and focuses the heading on a page turn", async () => {
    mount();
    const next = await link("Next");
    answer = () => new Promise(() => {});
    await userEvent.click(next);
    expect(await screen.findByRole("status", { name: "Loading conversations" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "First page talk" })).toBeNull();
    expect(h1("Conversations")).toHaveFocus();
  });

  it("sends no unknown parameter", async () => {
    mount("/conversations?ref=1");
    await link("First page talk");
    expect(calls()).toEqual(["/api/conversations"]);
  });

  it.each([
    ["an expired cursor", () => Promise.reject(new ApiError(400, null))],
    ["an empty page", () => listPage([])],
  ])("offers the first page after %s and focuses the heading", async (_, stale) => {
    answer = (path) => (path.includes("after=") ? stale() : standard(path));
    mount("/conversations?after=old");
    await userEvent.click(await screen.findByRole("button", { name: "Back to the first page" }, { timeout: 3000 }));
    expect(h1("Conversations")).toHaveFocus();
    expect(await link("First page talk")).toBeInTheDocument();
  });

  it("never shows a forgotten title again", async () => {
    const { history } = mount();
    const row = await link("First page talk");
    answer = (path) => (path.startsWith("/api/conversations/") ? Promise.reject(new ApiError(410, null)) : standard(path));
    await userEvent.click(row);
    expect(await screen.findByRole("heading", { level: 1, name: "Forgotten" })).toBeInTheDocument();
    expect(screen.queryByText(/First page talk/)).toBeNull();
    expect(screen.getByRole("link", { name: "All conversations" })).toBeInTheDocument();
    const refetch = held<ListPage<ConversationItem>>();
    answer = () => refetch.promise;
    act(() => history.back());
    await screen.findByRole("status", { name: "Loading conversations" });
    expect(screen.queryByText("First page talk")).toBeNull();
    await act(async () => refetch.resolve(listPage([])));
    await screen.findByText(/No conversations yet/);
    expect(screen.queryByText("First page talk")).toBeNull();
  });

  it("retries a failed conversation", async () => {
    answer = () => Promise.reject(new ApiError(500, null));
    mount(`/conversations/${ID}`);
    const retry = await screen.findByRole("button", { name: "Retry" }, { timeout: 3000 });
    answer = standard;
    await userEvent.click(retry);
    await waitFor(() => expect(h1("Second page talk")).toBeInTheDocument());
  });
});
