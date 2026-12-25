import { queryOptions } from "@tanstack/react-query";
import type { ListPage, TimelineChoices, TimelineMemory, TimelineParams, TimelinePeriods } from "../types/api";
import { apiFetch } from "./client";
import { scopeOf } from "../lib/timelineParams";
import { stringifySearch } from "../lib/searchParams";

export const timelinePeriodsOptions = (params: TimelineParams) => {
  const query = { ...scopeOf(params), year: params.year };
  return queryOptions({
    queryKey: ["timeline", "periods", query] as const,
    queryFn: () => apiFetch<TimelinePeriods>(`/api/timeline/periods${stringifySearch(query)}`),
  });
};

export const timelineMemoriesOptions = (params: TimelineParams) => {
  const { period, after, before } = params;
  const query = { ...scopeOf(params), period, after, before };
  return queryOptions({
    queryKey: ["timeline", "memories", query] as const,
    queryFn: () => apiFetch<ListPage<TimelineMemory>>(`/api/timeline/memories${stringifySearch(query)}`),
  });
};

export const timelineChoicesOptions = (node: string | undefined) =>
  queryOptions({
    queryKey: ["timeline", "choices", { node }] as const,
    queryFn: () => apiFetch<TimelineChoices>(`/api/timeline/choices${stringifySearch({ node })}`),
  });
