import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "./client";
import { getConversation, getConversations } from "./conversations";

function mockFetch(status: number, body: unknown) {
  const fn = vi.fn().mockResolvedValue(new Response(JSON.stringify(body), { status }));
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("conversations api", () => {
  it("encodes list cursors with same-origin credentials", async () => {
    const fn = mockFetch(200, { items: [], total: 0, next: null, prev: null });
    await getConversations({ after: "1.ab" });
    const [url, init] = fn.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/conversations?after=1.ab");
    expect(init.credentials).toBe("same-origin");
  });

  it("requests the detail path", async () => {
    const fn = mockFetch(200, {});
    await getConversation("0190f3a2-0000-7000-8000-000000000001");
    expect(fn.mock.calls[0]?.[0]).toBe("/api/conversations/0190f3a2-0000-7000-8000-000000000001");
  });

  it("maps 401 and keeps 404 status", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(getConversations({})).rejects.toBeInstanceOf(UnauthorizedError);
    mockFetch(404, { error: "not_found" });
    await expect(getConversation("x")).rejects.toMatchObject({ status: 404 });
    await expect(getConversation("x")).rejects.toBeInstanceOf(ApiError);
  });
});
