import { afterEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./client";
import { getLibraryDocuments, getLibraryNodes } from "./library";

function mockFetch(status: number, body: unknown) {
  const fn = vi.fn().mockResolvedValue(new Response(JSON.stringify(body), { status }));
  vi.stubGlobal("fetch", fn);
  return fn;
}

const page = { items: [], total: 0, next: null, prev: null };

afterEach(() => vi.unstubAllGlobals());

describe("library api", () => {
  it("encodes node params with same-origin credentials", async () => {
    const fn = mockFetch(200, page);
    await getLibraryNodes({ type: "Person", sort: "newest", after: "1.a b" });
    const [url, init] = fn.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/library/nodes?type=Person&sort=newest&after=1.a+b");
    expect(init.credentials).toBe("same-origin");
  });

  it("drops view and encodes document params", async () => {
    const fn = mockFetch(200, page);
    await getLibraryDocuments({ view: "documents", kind: "journal", from: "2026-01-01", before: "c" });
    expect(fn.mock.calls[0]?.[0]).toBe("/api/library/documents?from=2026-01-01&kind=journal&before=c");
  });

  it("sends no query string without params", async () => {
    const fn = mockFetch(200, page);
    await getLibraryNodes({});
    expect(fn.mock.calls[0]?.[0]).toBe("/api/library/nodes");
  });

  it("maps 401 to UnauthorizedError", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(getLibraryNodes({})).rejects.toBeInstanceOf(UnauthorizedError);
  });
});
