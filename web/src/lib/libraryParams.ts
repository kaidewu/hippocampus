import type { Author, CursorParams, DocKind, LibraryParams, NodeType } from "../types/api";
import { NODE_TYPES } from "./nodeTypes";
import { validDate } from "./searchParams";

const MAX_CURSOR = 1024;
const KINDS: DocKind[] = ["reflection", "journal", "analysis"];

function str(raw: Record<string, unknown>, key: string): string | undefined {
  const value = raw[key];
  return typeof value === "string" && value !== "" ? value : undefined;
}

export function normalizeCursor(raw: Record<string, unknown>): CursorParams {
  const after = str(raw, "after");
  const before = str(raw, "before");
  if (after && before) return {};
  const out: CursorParams = {};
  if (after && after.length <= MAX_CURSOR) out.after = after;
  if (before && before.length <= MAX_CURSOR) out.before = before;
  return out;
}

export function normalizeLibrary(raw: Record<string, unknown>): LibraryParams {
  const documents = raw.view === "documents";
  const out: LibraryParams = documents ? { view: "documents" } : {};
  const sort = str(raw, "sort");
  if (documents) {
    const kind = str(raw, "kind");
    if (kind && (KINDS as string[]).includes(kind)) out.kind = kind as DocKind;
    const author = str(raw, "author");
    if (author === "user" || author === "agent") out.author = author as Author;
    let from = str(raw, "from");
    let to = str(raw, "to");
    if (from && !validDate(from)) from = undefined;
    if (to && !validDate(to)) to = undefined;
    if (from && to && from > to) [from, to] = [to, from];
    if (from) out.from = from;
    if (to) out.to = to;
    if (sort === "oldest") out.sort = sort;
  } else {
    const type = str(raw, "type");
    if (type && (NODE_TYPES as string[]).includes(type)) out.type = type as NodeType;
    if (sort === "newest" || sort === "oldest") out.sort = sort;
  }
  return { ...out, ...normalizeCursor(raw) };
}

export function libraryApiQuery(params: LibraryParams): Record<string, string> {
  const query: Record<string, string> = { ...params };
  delete query.view;
  return query;
}
