import type { Author, NodeType, SearchParams } from "../types/api";
import { NODE_TYPES } from "./nodeTypes";

const KEYS = ["q", "type", "from", "to", "lang", "author", "client", "view", "kind", "sort", "after", "before", "hide", "self", "entity", "op", "device"] as const;
const MAX_Q = 1000;
const MAX_CLIENT = 64;

export const parseSearch = (search: string): Record<string, string> =>
  Object.fromEntries(new URLSearchParams(search));

export function stringifySearch(search: Record<string, unknown>): string {
  const params = new URLSearchParams();
  const keys = [...KEYS, ...Object.keys(search).filter((k) => !(KEYS as readonly string[]).includes(k))];
  for (const key of keys) {
    const value = search[key];
    if (typeof value === "string" && value !== "") params.set(key, value);
  }
  const text = params.toString();
  return text ? `?${text}` : "";
}

export function validDate(value: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const year = Number(value.slice(0, 4));
  if (year < 1900 || year > 2100) return false;
  const date = new Date(`${value}T00:00:00Z`);
  return !Number.isNaN(date.getTime()) && date.toISOString().startsWith(value);
}

export function normalizeSearch(raw: Record<string, unknown>): SearchParams {
  const str = (key: string): string | undefined => (typeof raw[key] === "string" ? (raw[key] as string) : undefined);
  const out: SearchParams = { q: (str("q") ?? "").trim().slice(0, MAX_Q) };
  const type = str("type");
  if (type && (NODE_TYPES as string[]).includes(type)) out.type = type as NodeType;
  const author = str("author");
  if (author === "user" || author === "agent") out.author = author as Author;
  let from = str("from");
  let to = str("to");
  if (from && !validDate(from)) from = undefined;
  if (to && !validDate(to)) to = undefined;
  if (from && to && from > to) [from, to] = [to, from];
  if (from) out.from = from;
  if (to) out.to = to;
  const lang = str("lang");
  if (lang && /^([a-z]{2}|und)$/.test(lang)) out.lang = lang;
  const client = str("client");
  if (client && client.length <= MAX_CLIENT && /^[\x20-\x7e]+$/.test(client)) out.client = client;
  return out;
}
