import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError, apiFetch } from "./client";

function mockFetch(status: number, body?: unknown) {
  const fn = vi.fn().mockResolvedValue(
    new Response(body === undefined ? null : JSON.stringify(body), { status }),
  );
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("apiFetch", () => {
  it("throws UnauthorizedError on 401", async () => {
    mockFetch(401, { error: "unauthorized" });
    const err = await apiFetch("/api/session").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(UnauthorizedError);
    expect((err as UnauthorizedError).body?.error).toBe("unauthorized");
  });

  it("throws ApiError with retry_after_secs on 429", async () => {
    mockFetch(429, { error: "locked", retry_after_secs: 30 });
    const err = await apiFetch("/api/session").catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err).not.toBeInstanceOf(UnauthorizedError);
    expect((err as ApiError).status).toBe(429);
    expect((err as ApiError).body?.retry_after_secs).toBe(30);
  });

  it("sends same-origin credentials and a JSON content type on bodies", async () => {
    const fn = mockFetch(200, { expires_in_secs: 10 });
    await apiFetch("/api/session", { method: "POST", body: { password: "invented-pass" } });
    const init = fn.mock.calls[0]?.[1] as RequestInit;
    expect(init.credentials).toBe("same-origin");
    expect(init.headers).toEqual({ "Content-Type": "application/json" });
    expect(init.body).toBe('{"password":"invented-pass"}');
  });

  it("sends no content type without a body and returns undefined on 204", async () => {
    const fn = mockFetch(204);
    await expect(apiFetch("/api/session", { method: "DELETE" })).resolves.toBeUndefined();
    expect((fn.mock.calls[0]?.[1] as RequestInit).headers).toBeUndefined();
  });

  it("wraps a non-JSON error body as ApiError with null body", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("boom", { status: 500 })));
    const err = await apiFetch("/x").catch((e: unknown) => e);
    expect((err as ApiError).status).toBe(500);
    expect((err as ApiError).body).toBeNull();
  });
});
