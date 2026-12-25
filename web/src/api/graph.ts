import { queryOptions } from "@tanstack/react-query";
import type { GraphResponse } from "../types/api";
import { apiFetch } from "./client";

export const getGraph = () => apiFetch<GraphResponse>("/api/graph");

export const graphQueryOptions = () => queryOptions({ queryKey: ["graph"] as const, queryFn: getGraph, refetchOnWindowFocus: false, refetchOnReconnect: false });
