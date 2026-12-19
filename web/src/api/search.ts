import { keepPreviousData, queryOptions, skipToken } from "@tanstack/react-query";
import type { SearchFacets, SearchParams, SearchResponse } from "../types/api";
import { apiFetch } from "./client";
import { stringifySearch } from "../lib/searchParams";

export const searchMemory = (params: SearchParams) =>
  apiFetch<SearchResponse>(`/api/search${stringifySearch({ ...params })}`);

export const getSearchFacets = () => apiFetch<SearchFacets>("/api/search/facets");

export const searchQueryOptions = (params: SearchParams) =>
  queryOptions({
    queryKey: ["search", params] as const,
    queryFn: params.q ? () => searchMemory(params) : skipToken,
    placeholderData: keepPreviousData,
  });

export const facetsQueryOptions = () =>
  queryOptions({ queryKey: ["search-facets"] as const, queryFn: getSearchFacets });
