import { afterEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./client";
import { getSearchFacets, searchMemory } from "./search";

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

  it("maps 401 to UnauthorizedError", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(searchMemory({ q: "x" })).rejects.toBeInstanceOf(UnauthorizedError);
  });
});
