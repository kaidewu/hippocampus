import { queryOptions } from "@tanstack/react-query";
import type { DocumentDetail } from "../types/api";
import { apiFetch } from "./client";

export const getDocument = (key: string) => apiFetch<DocumentDetail>(`/api/docs/${encodeURIComponent(key)}`);

export const documentQueryOptions = (key: string) =>
  queryOptions({ queryKey: ["document", key] as const, queryFn: () => getDocument(key) });
