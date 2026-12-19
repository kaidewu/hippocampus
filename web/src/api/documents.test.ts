import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "./client";
import { getDocument } from "./documents";

function mockFetch(status: number, body: unknown) {
  const fn = vi.fn().mockResolvedValue(new Response(JSON.stringify(body), { status }));
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("documents api", () => {
  it("requests the document path with same-origin credentials", async () => {
    const fn = mockFetch(200, {});
    await getDocument("x4b8tq");
    const [url, init] = fn.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/docs/x4b8tq");
    expect(init.credentials).toBe("same-origin");
  });

  it("maps 401 and keeps 410 status", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(getDocument("x4b8tq")).rejects.toBeInstanceOf(UnauthorizedError);
    mockFetch(410, { error: "forgotten" });
    await expect(getDocument("x4b8tq")).rejects.toBeInstanceOf(ApiError);
    await expect(getDocument("x4b8tq")).rejects.toMatchObject({ status: 410 });
  });
});
