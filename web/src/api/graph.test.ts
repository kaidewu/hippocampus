import { afterEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./client";
import { getGraph, graphQueryOptions } from "./graph";

function mockFetch(status: number, body: unknown) {
  const fn = vi.fn().mockImplementation(() => Promise.resolve(new Response(JSON.stringify(body), { status })));
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("graph api", () => {
  it("requests /api/graph with same-origin credentials", async () => {
    const fn = mockFetch(200, { nodes: [], links: [], total: 0 });
    await expect(getGraph()).resolves.toEqual({ nodes: [], links: [], total: 0 });
    expect((fn.mock.calls[0] as [string])[0]).toBe("/api/graph");
    expect((fn.mock.calls[0] as [string, RequestInit])[1].credentials).toBe("same-origin");
  });

  it("maps 401 to UnauthorizedError", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(getGraph()).rejects.toBeInstanceOf(UnauthorizedError);
  });

  it("uses one query key", () => {
    expect(graphQueryOptions().queryKey).toEqual(["graph"]);
  });
});
