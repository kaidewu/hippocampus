import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import type { LibraryDoc, LibraryNode, LibraryParams, ListPage } from "../types/api";
import { apiFetch } from "./client";
import { libraryApiQuery } from "../lib/libraryParams";
import { stringifySearch } from "../lib/searchParams";

const query = (params: LibraryParams) => stringifySearch(libraryApiQuery(params));

export const getLibraryNodes = (params: LibraryParams) =>
  apiFetch<ListPage<LibraryNode>>(`/api/library/nodes${query(params)}`);

export const getLibraryDocuments = (params: LibraryParams) =>
  apiFetch<ListPage<LibraryDoc>>(`/api/library/documents${query(params)}`);

export const libraryNodesQueryOptions = (params: LibraryParams) =>
  queryOptions({
    queryKey: ["library", "entities", params] as const,
    queryFn: () => getLibraryNodes(params),
    placeholderData: keepPreviousData,
  });

export const libraryDocumentsQueryOptions = (params: LibraryParams) =>
  queryOptions({
    queryKey: ["library", "documents", params] as const,
    queryFn: () => getLibraryDocuments(params),
    placeholderData: keepPreviousData,
  });
