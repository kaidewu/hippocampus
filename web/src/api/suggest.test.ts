import { skipToken } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { suggestPages, suggestQueryOptions } from "./suggest";

afterEach(() => vi.unstubAllGlobals());

describe("suggest api", () => {
  it("encodes the text as one q parameter", async () => {
    const fetchMock = vi.fn().mockResolvedValue(new Response(JSON.stringify({ pages: [] })));
    vi.stubGlobal("fetch", fetchMock);
    await suggestPages("a&limit=9 %_ñ");
    const url = new URL(String(fetchMock.mock.calls[0]?.[0]), "http://localhost");
    expect(url.pathname).toBe("/api/suggest");
    expect([...url.searchParams]).toEqual([["q", "a&limit=9 %_ñ"]]);
  });

  it("skips without text and never keeps or retries answers", () => {
    expect(suggestQueryOptions(null).queryFn).toBe(skipToken);
    const options = suggestQueryOptions("mar");
    expect(options.queryKey).toEqual(["suggest", "mar"]);
    expect(options).toMatchObject({
      retry: false,
      staleTime: 0,
      gcTime: 0,
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
    });
    expect(options.placeholderData).toBeUndefined();
  });
});
