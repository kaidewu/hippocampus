import { queryOptions, type Query } from "@tanstack/react-query";
import { handleKey } from "../lib/format";
import { stringifySearch } from "../lib/searchParams";
import type { RelationDetail, Relationship } from "../types/api";
import { ApiError, apiFetch } from "./client";

/** Answers meaning the relationship is no longer there to show. */
export const GONE = new Set([404, 409, 410]);

export const getRelation = ({ from, edge_type, to }: Relationship) =>
  apiFetch<RelationDetail>(`/api/relation${stringifySearch({ from: handleKey(from.handle), type: edge_type, to: handleKey(to.handle) })}`);

const stillThere = ({ state }: Query<RelationDetail, Error, RelationDetail, readonly string[]>) =>
  !(state.error instanceof ApiError && GONE.has(state.error.status));

/** Never cached past the reader, so a forgotten text cannot come back. */
export const relationQueryOptions = (r: Relationship) =>
  queryOptions({
    queryKey: ["relation", r.from.handle, r.edge_type, r.to.handle] as readonly string[],
    queryFn: () => getRelation(r),
    staleTime: 0,
    gcTime: 0,
    refetchOnWindowFocus: stillThere,
    refetchOnReconnect: stillThere,
  });
