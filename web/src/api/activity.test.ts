import { afterEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./client";
import { activityApiQuery } from "../lib/activityParams";
import { getActivity, getActivityFacets } from "./activity";

function mockFetch(status: number, body: unknown) {
  const fn = vi.fn().mockImplementation(() => Promise.resolve(new Response(JSON.stringify(body), { status })));
  vi.stubGlobal("fetch", fn);
  return fn;
}

afterEach(() => vi.unstubAllGlobals());

describe("activity api", () => {
  it("requests activity and facets URLs with same-origin credentials", async () => {
    const fn = mockFetch(200, {});
    await getActivity({}, null);
    await getActivity({}, "1783242000250.00003.9");
    await getActivityFacets();
    expect(fn.mock.calls.map((c) => c[0])).toEqual([
      "/api/activity",
      "/api/activity?before=1783242000250.00003.9",
      "/api/activity/facets",
    ]);
    expect((fn.mock.calls[0] as [string, RequestInit])[1].credentials).toBe("same-origin");
  });

  it("sends filters as from and to milliseconds", async () => {
    const fn = mockFetch(200, {});
    const params = { from: "2026-03-02", to: "2026-03-03", op: "create" };
    await getActivity(params, null);
    const q = activityApiQuery(params);
    const url = String(fn.mock.calls[0]?.[0]);
    expect(url).toContain(`from=${q.from}`);
    expect(url).toContain(`to=${q.to}`);
    expect(url).toContain("op=create");
  });

  it("maps 401", async () => {
    mockFetch(401, { error: "unauthorized" });
    await expect(getActivity({}, null)).rejects.toBeInstanceOf(UnauthorizedError);
  });
});
