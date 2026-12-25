import { QueryClient, QueryObserver, type QueryObserverOptions } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./client";
import { getLibraryDocuments, getLibraryNodes, libraryDocumentsQueryOptions, libraryNodesQueryOptions } from "./library";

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

describe("library query options", () => {
  it.each([
    ["nodes", libraryNodesQueryOptions, { type: "Person" }],
    ["documents", libraryDocumentsQueryOptions, { view: "documents", kind: "journal" }],
  ] as const)("%s: a new key has no data until its own answer arrives", async (_, options, filtered) => {
    const answer = (total: number) => new Response(JSON.stringify({ ...page, total }));
    let release: (response: Response) => void = () => {};
    const fn = vi.fn()
      .mockResolvedValueOnce(answer(1))
      .mockReturnValueOnce(new Promise<Response>((resolve) => (release = resolve)));
    vi.stubGlobal("fetch", fn);
    const of = (params: object) => options(params) as unknown as QueryObserverOptions<{ total: number }>;
    const observer = new QueryObserver(new QueryClient(), of({}));
    const unsubscribe = observer.subscribe(() => {});
    await vi.waitFor(() => expect(observer.getCurrentResult().data?.total).toBe(1));
    observer.setOptions(of(filtered));
    expect(observer.getCurrentResult().data).toBeUndefined();
    release(answer(2));
    await vi.waitFor(() => expect(observer.getCurrentResult().data?.total).toBe(2));
    unsubscribe();
  });
});
