import { infiniteQueryOptions, queryOptions } from "@tanstack/react-query";
import type { HistoryPage, LibraryDoc, ListPage, NodeDetail } from "../types/api";
import { apiFetch } from "./client";
import { stringifySearch } from "../lib/searchParams";

const base = (key: string) => `/api/nodes/${encodeURIComponent(key)}`;

export const getNode = (key: string) => apiFetch<NodeDetail>(base(key));

export const getNodeDocuments = (key: string, after: string | null) =>
  apiFetch<ListPage<LibraryDoc>>(`${base(key)}/documents${stringifySearch({ after })}`);

export const getNodeHistory = (key: string, before: string | null) =>
  apiFetch<HistoryPage>(`${base(key)}/history${stringifySearch({ before })}`);

export const nodeQueryOptions = (key: string) =>
  queryOptions({ queryKey: ["node", key] as const, queryFn: () => getNode(key) });

export const nodeDocumentsInfiniteOptions = (key: string) =>
  infiniteQueryOptions({
    queryKey: ["node-documents", key] as const,
    queryFn: ({ pageParam }) => getNodeDocuments(key, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (page: ListPage<LibraryDoc>) => page.next,
  });

export const nodeHistoryInfiniteOptions = (key: string) =>
  infiniteQueryOptions({
    queryKey: ["node-history", key] as const,
    queryFn: ({ pageParam }) => getNodeHistory(key, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (page: HistoryPage) => page.next,
  });
