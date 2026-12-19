import type { ActivityParams } from "../types/api";
import { validDate } from "./searchParams";

const MAX_FACET = 64;

export const ENTITIES: [string, string][] = [
  ["node", "Entity"],
  ["document", "Document"],
  ["node_document", "Document link"],
  ["edge", "Link"],
  ["persona", "Persona"],
  ["original", "Original text"],
  ["marker", "Marker"],
  ["blob", "Blob"],
  ["attachment", "Attachment"],
  ["conversation", "Conversation"],
];

export const OPS: [string, string][] = [
  ["create", "Created"],
  ["update", "Updated"],
  ["add_alias", "Alias added"],
  ["merge", "Merged"],
  ["add", "Added"],
  ["set", "Set"],
  ["redact", "Forgotten"],
];

const FACET_KEYS = ["device", "client"] as const;

export function normalizeActivity(raw: Record<string, unknown>): ActivityParams {
  const str = (key: string): string | undefined =>
    typeof raw[key] === "string" && raw[key] !== "" ? (raw[key] as string) : undefined;
  const out: ActivityParams = {};
  let from = str("from");
  let to = str("to");
  if (from && !validDate(from)) from = undefined;
  if (to && !validDate(to)) to = undefined;
  if (from && to && from > to) [from, to] = [to, from];
  if (from) out.from = from;
  if (to) out.to = to;
  const entity = str("entity");
  if (entity && ENTITIES.some(([v]) => v === entity)) out.entity = entity;
  const op = str("op");
  if (op && OPS.some(([v]) => v === op)) out.op = op;
  for (const key of FACET_KEYS) {
    const value = str(key);
    if (value && value.length <= MAX_FACET && ![...value].some((c) => c < " " || c === "\x7f")) out[key] = value;
  }
  return out;
}

const localMs = (day: string, offset: number): string => {
  const [y = 0, m = 1, d = 1] = day.split("-").map(Number);
  return String(new Date(y, m - 1, d + offset).getTime());
};

export function activityApiQuery(p: ActivityParams): Record<string, string> {
  const query: Record<string, string> = {};
  if (p.from) query.from = localMs(p.from, 0);
  if (p.to) query.to = localMs(p.to, 1);
  for (const key of ["entity", "op", "device", "client"] as const) {
    const value = p[key];
    if (value) query[key] = value;
  }
  return query;
}

export const hasActivityFilters = (p: ActivityParams): boolean => Object.keys(p).length > 0;
