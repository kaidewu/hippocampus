import { queryOptions } from "@tanstack/react-query";
import type { DictionaryParams, ListPage, SearchNode } from "../types/api";
import { apiFetch } from "./client";
import { stringifySearch } from "../lib/searchParams";

export const dictionaryQueryOptions = ({ q, after, before }: DictionaryParams) =>
  queryOptions({
    queryKey: ["dictionary", { q, after, before }] as const,
    queryFn: () => apiFetch<ListPage<SearchNode>>(`/api/dictionary${stringifySearch({ q, after, before })}`),
  });
