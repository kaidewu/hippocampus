import { queryOptions } from "@tanstack/react-query";
import type { LivingPersona } from "../types/api";
import { apiFetch } from "./client";

export const getPersona = () => apiFetch<LivingPersona>("/api/persona");

export const personaQueryOptions = () => queryOptions({ queryKey: ["persona"] as const, queryFn: getPersona });
