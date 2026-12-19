import { infiniteQueryOptions, queryOptions } from "@tanstack/react-query";
import type { ActivityFacets, ActivityPage, ActivityParams } from "../types/api";
import { apiFetch } from "./client";
import { activityApiQuery } from "../lib/activityParams";
import { stringifySearch } from "../lib/searchParams";

export const getActivity = (params: ActivityParams, before: string | null) =>
  apiFetch<ActivityPage>(`/api/activity${stringifySearch({ ...activityApiQuery(params), before })}`);

export const getActivityFacets = () => apiFetch<ActivityFacets>("/api/activity/facets");

export const activityInfiniteOptions = (params: ActivityParams) =>
  infiniteQueryOptions({
    queryKey: ["activity", params] as const,
    queryFn: ({ pageParam }) => getActivity(params, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (page: ActivityPage) => page.next,
  });

export const activityFacetsOptions = () =>
  queryOptions({ queryKey: ["activity-facets"] as const, queryFn: getActivityFacets });
