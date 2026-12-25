import type { TimelineParams } from "../types/api";
import { normalizeCursor } from "./libraryParams";

export const FILTERS = ["person", "place", "emotion", "theme"] as const;
const SCOPE = ["node", ...FILTERS] as const;
const PAGE_KEY = /^[0-9abcdefghjkmnpqrstvwxyz]{6,16}$/;

export type TimelineScope = Pick<TimelineParams, (typeof SCOPE)[number]>;

export function scopeOf(params: TimelineParams): TimelineScope {
  return Object.fromEntries(SCOPE.flatMap((k) => (params[k] ? [[k, params[k]]] : [])));
}

/** Mirrors the server's check, so a hand-typed URL never earns a 400. */
export function normalizeTimeline(raw: Record<string, unknown>): TimelineParams {
  const out: TimelineParams = {};
  const match = (key: string, pattern: RegExp) => {
    const value = raw[key];
    return typeof value === "string" && pattern.test(value) ? value : undefined;
  };
  for (const key of SCOPE) {
    const value = match(key, PAGE_KEY);
    if (value) out[key] = value;
  }
  const period = match("period", /^(\d{4}(-(0[1-9]|1[0-2]))?|undated)$/);
  if (period) return { ...out, period, ...normalizeCursor(raw) };
  const year = match("year", /^\d{4}$/);
  if (year) out.year = year;
  return out;
}
