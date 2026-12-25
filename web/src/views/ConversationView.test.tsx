import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { ConversationDetail } from "../types/api";

const api = vi.hoisted(() => ({ getConversation: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/conversations", async () => {
  const { queryOptions } = await import("@tanstack/react-query");
  return {
    conversationsQueryOptions: vi.fn(),
    conversationQueryOptions: (id: string) => queryOptions({ queryKey: ["conversation", id] as const, queryFn: () => api.getConversation(id) }),
  };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const ID = "0b8f1c7e-1111-4222-8333-444455556666";
const detail = (over: Partial<ConversationDetail> = {}): ConversationDetail => ({
  id: ID, external_id: "sess-1", title: "Planning the kiln shed", client: "claude-code", project: null,
  started_at: new Date(2026, 6, 5, 9, 3).getTime(), ended_at: new Date(2026, 6, 5, 9, 33).getTime(), msg_count: 2,
  transcript: { preamble: "", turns: [
    { role: "user", at: null, subagent: false, blocks: [{ type: "text", text: "How tall should the shed be?" }] },
    { role: "assistant", at: null, subagent: false, blocks: [{ type: "text", text: "About two metres." }] },
  ] },
  ...over,
});

function mount() {
  const app = createApp(createMemoryHistory({ initialEntries: [`/conversations/${ID}`] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.getConversation.mockResolvedValue(detail());
});

describe("ConversationView", () => {
  it("full: title, meta line and turns", async () => {
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: "Planning the kiln shed" })).toBeInTheDocument();
    expect(screen.getByText("2026-07-05 09:03")).toBeInTheDocument();
    expect(screen.getByText("30 min")).toBeInTheDocument();
    expect(screen.getByText("2 messages")).toBeInTheDocument();
    expect(screen.getByText("Session sess-1")).toBeInTheDocument();
    expect(screen.getByText("How tall should the shed be?")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "All conversations" })).toBeInTheDocument();
  });

  it("names client and project apart when they are equal", async () => {
    api.getConversation.mockResolvedValue(detail({ client: "kiln", project: "kiln" }));
    mount();
    expect(await screen.findByText("Saved from kiln")).toBeInTheDocument();
    expect(screen.getByText("Project kiln")).toBeInTheDocument();
  });

  it("loading", async () => {
    api.getConversation.mockReturnValue(new Promise(() => {}));
    mount();
    expect(await screen.findByRole("status", { name: "Loading conversation" })).toBeInTheDocument();
  });

  it("404 shows not-found copy with a back link and no Retry", async () => {
    api.getConversation.mockRejectedValue(new ApiError(404, null));
    mount();
    expect(await screen.findByText("This conversation was not found.", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "All conversations" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("500 shows ErrorState with Retry", async () => {
    api.getConversation.mockRejectedValue(new ApiError(500, null));
    mount();
    expect(await screen.findByRole("alert", {}, { timeout: 3000 })).toHaveTextContent("Could not load this conversation.");
    api.getConversation.mockResolvedValue(detail());
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("heading", { level: 1 })).toBeInTheDocument();
  });

  it("empty transcript", async () => {
    api.getConversation.mockResolvedValue(detail({ transcript: { preamble: "", turns: [] } }));
    mount();
    expect(await screen.findByText("This conversation has no readable text.")).toBeInTheDocument();
  });
});
