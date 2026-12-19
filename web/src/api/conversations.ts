import { keepPreviousData, queryOptions } from "@tanstack/react-query";
import type { ConversationDetail, ConversationItem, CursorParams, ListPage } from "../types/api";
import { apiFetch } from "./client";
import { stringifySearch } from "../lib/searchParams";

export const getConversations = (params: CursorParams) =>
  apiFetch<ListPage<ConversationItem>>(`/api/conversations${stringifySearch({ ...params })}`);

export const getConversation = (id: string) =>
  apiFetch<ConversationDetail>(`/api/conversations/${encodeURIComponent(id)}`);

export const conversationsQueryOptions = (params: CursorParams) =>
  queryOptions({
    queryKey: ["conversations", params] as const,
    queryFn: () => getConversations(params),
    placeholderData: keepPreviousData,
  });

export const conversationQueryOptions = (id: string) =>
  queryOptions({ queryKey: ["conversation", id] as const, queryFn: () => getConversation(id) });
