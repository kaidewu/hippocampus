import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { ConversationItem, ListPage } from "../types/api";

const api = vi.hoisted(() => ({ getConversations: vi.fn(), getConversation: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/conversations", async () => {
  const { queryOptions, keepPreviousData } = await import("@tanstack/react-query");
  return {
    conversationsQueryOptions: (p: never) => queryOptions({ queryKey: ["conversations", p] as const, queryFn: () => api.getConversations(p) as Promise<ListPage<ConversationItem>>, placeholderData: keepPreviousData }),
    conversationQueryOptions: (id: string) => queryOptions({ queryKey: ["conversation", id] as const, queryFn: () => api.getConversation(id) }),
  };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const ID = "0b8f1c7e-1111-4222-8333-444455556666";
const item = (over: Partial<ConversationItem> = {}): ConversationItem => ({
  id: ID, external_id: "sess-1", title: "Planning the kiln shed", client: "claude-code", project: null,
  started_at: new Date(2026, 6, 5, 9, 3).getTime(), ended_at: null, msg_count: 12, ...over,
});
const page = (items: ConversationItem[], over: Partial<ListPage<ConversationItem>> = {}): ListPage<ConversationItem> => ({ items, total: items.length, next: null, prev: null, ...over });

function mount(path: string) {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.getConversations.mockResolvedValue(page([item()], { total: 40, next: "c2" }));
});

describe("ConversationsView", () => {
  it("full: link, local date, count and pager", async () => {
    mount("/conversations");
    expect(await screen.findByRole("link", { name: "Planning the kiln shed" })).toHaveAttribute("href", `/conversations/${ID}`);
    expect(screen.getByText("2026-07-05 09:03")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("40 conversations");
    expect(screen.getByRole("link", { name: "Next" })).toBeInTheDocument();
  });

  it("shows a dash for unknown start and count", async () => {
    api.getConversations.mockResolvedValue(page([item({ started_at: null, msg_count: null })]));
    mount("/conversations");
    await screen.findByRole("link", { name: "Planning the kiln shed" });
    expect(screen.getAllByText("—").length).toBeGreaterThanOrEqual(3);
  });

  it("loading", async () => {
    api.getConversations.mockReturnValue(new Promise(() => {}));
    mount("/conversations");
    expect(await screen.findByRole("status", { name: "Loading conversations" })).toBeInTheDocument();
  });

  it("empty", async () => {
    api.getConversations.mockResolvedValue(page([]));
    mount("/conversations");
    expect(await screen.findByText(/No conversations yet/)).toBeInTheDocument();
  });

  it("error retries", async () => {
    api.getConversations.mockRejectedValue(new ApiError(500, null));
    mount("/conversations");
    expect(await screen.findByRole("alert", {}, { timeout: 3000 })).toHaveTextContent("Could not load conversations.");
    api.getConversations.mockResolvedValue(page([item()]));
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: "Planning the kiln shed" })).toBeInTheDocument();
  });
});
