import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "./client";
import { getNode, getNodeDocuments, getNodeHistory, nodeDocumentsInfiniteOptions, nodeExamplesQueryOptions, nodeHistoryInfiniteOptions } from "./nodes";

function mockFetch(status: number, body: unknown) {
  const fn = vi.fn().mockImplementation(() => Promise.resolve(new Response(JSON.stringify(body), { status })));
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("nodes api", () => {
  it("requests node, documents and history URLs with same-origin credentials", async () => {
    const fn = mockFetch(200, {});
    await getNode("abc123");
    for (const author of ["user", "agent"] as const) {
      await getNodeDocuments("abc123", author, null);
      await getNodeDocuments("abc123", author, "c");
    }
    await getNodeHistory("abc123", "c");
    const urls = fn.mock.calls.map((c) => c[0]);
    expect(urls).toEqual([
      "/api/nodes/abc123",
      "/api/nodes/abc123/documents?author=user",
      "/api/nodes/abc123/documents?author=user&after=c",
      "/api/nodes/abc123/documents?author=agent",
      "/api/nodes/abc123/documents?author=agent&after=c",
      "/api/nodes/abc123/history?before=c",
    ]);
    expect((fn.mock.calls[0] as [string, RequestInit])[1].credentials).toBe("same-origin");
  });

  it("maps 401 and keeps 410 status", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(getNode("abc123")).rejects.toBeInstanceOf(UnauthorizedError);
    mockFetch(410, { error: "forgotten" });
    await expect(getNode("abc123")).rejects.toBeInstanceOf(ApiError);
    await expect(getNode("abc123")).rejects.toMatchObject({ status: 410 });
  });

  it("stops paging when next is null and follows a cursor otherwise", () => {
    const docs = nodeDocumentsInfiniteOptions("abc123", "user");
    const page = { items: [], total: 0, prev: null };
    expect(docs.getNextPageParam({ ...page, next: null }, [], null, [])).toBeNull();
    expect(docs.getNextPageParam({ ...page, next: "c2" }, [], null, [])).toBe("c2");
    const hist = nodeHistoryInfiniteOptions("abc123");
    expect(hist.getNextPageParam({ items: [], next: null }, [], null, [])).toBeNull();
    expect(hist.getNextPageParam({ items: [], next: "h2" }, [], null, [])).toBe("h2");
  });

  it("appends history pages through the cursor", async () => {
    const fn = vi
      .fn()
      .mockResolvedValueOnce(new Response(JSON.stringify({ items: [], next: "h2" })))
      .mockResolvedValueOnce(new Response(JSON.stringify({ items: [], next: null })));
    vi.stubGlobal("fetch", fn);
    const client = new QueryClient();
    const options = nodeHistoryInfiniteOptions("abc123");
    await client.fetchInfiniteQuery({ ...options, pages: 2 });
    expect(fn.mock.calls.map((c) => c[0])).toEqual(["/api/nodes/abc123/history", "/api/nodes/abc123/history?before=h2"]);
  });

  it("reads examples by any author under its own key, always stale", async () => {
    const fn = mockFetch(200, {});
    const options = nodeExamplesQueryOptions("abc123");
    await new QueryClient().fetchQuery(options);
    expect(fn.mock.calls.map((c) => c[0])).toEqual(["/api/nodes/abc123/documents"]);
    expect(options.queryKey).toEqual(["node-examples", "abc123"]);
    expect(options.staleTime).toBe(0);
  });
});
