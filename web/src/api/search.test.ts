import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./client";
import { getSearchFacets, searchMemory, searchQueryOptions } from "./search";

function mockFetch(status: number, body: unknown) {
  const fn = vi.fn().mockResolvedValue(new Response(JSON.stringify(body), { status }));
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("search api", () => {
  it("encodes params and sends same-origin credentials", async () => {
    const fn = mockFetch(200, { nodes: [], docs: [], beyond_caps: 0, semantic: "on" });
    await searchMemory({ q: "a&b ñ", type: "Person" });
    const [url, init] = fn.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/search?q=a%26b+%C3%B1&type=Person");
    expect(init.credentials).toBe("same-origin");
  });

  it("fetches facets", async () => {
    const fn = mockFetch(200, { clients: ["c"], langs: ["es"] });
    await expect(getSearchFacets()).resolves.toEqual({ clients: ["c"], langs: ["es"] });
    expect(fn.mock.calls[0]?.[0]).toBe("/api/search/facets");
  });

  it("has no data for a new query until its own answer arrives", async () => {
    const answer = (beyond: number) =>
      new Response(JSON.stringify({ nodes: [], docs: [], beyond_caps: beyond, semantic: "on" }));
    let release = () => {};
    const held = new Promise<Response>((resolve) => (release = () => resolve(answer(2))));
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(answer(1)).mockReturnValueOnce(held));
    const observer = new QueryObserver(new QueryClient(), searchQueryOptions({ q: "first" }));
    const unsubscribe = observer.subscribe(() => {});
    await vi.waitFor(() => expect(observer.getCurrentResult().data?.beyond_caps).toBe(1));

    observer.setOptions(searchQueryOptions({ q: "second" }));
    expect(observer.getCurrentResult().data).toBeUndefined();
    expect(observer.getCurrentResult().status).toBe("pending");
    release();
    await vi.waitFor(() => expect(observer.getCurrentResult().data?.beyond_caps).toBe(2));
    unsubscribe();
  });

  it("maps 401 to UnauthorizedError", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(searchMemory({ q: "x" })).rejects.toBeInstanceOf(UnauthorizedError);
  });
});
