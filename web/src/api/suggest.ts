import { queryOptions, skipToken } from "@tanstack/react-query";
import type { SuggestResponse } from "../types/api";
import { apiFetch } from "./client";

export const suggestPages = (q: string) =>
  apiFetch<SuggestResponse>(`/api/suggest?${new URLSearchParams({ q })}`);

// Nothing is kept: a forgotten page must not come back from the cache.
export const suggestQueryOptions = (asked: string | null) =>
  queryOptions({
    queryKey: ["suggest", asked] as const,
    queryFn: asked === null ? skipToken : () => suggestPages(asked),
    retry: false,
    staleTime: 0,
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
