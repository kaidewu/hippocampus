import type { DictionaryParams } from "../types/api";
import { normalizeCursor } from "./libraryParams";

const MAX_Q = 200;

// Mirrors the server's check, so a hand-typed URL never earns a 400.
function lookup(raw: unknown): string | undefined {
  if (typeof raw !== "string") return undefined;
  const q = [...raw.trim()].slice(0, MAX_Q).join("").trim();
  if (/\p{Cc}/u.test(q) || !q.normalize("NFKD").replace(/[\p{M}\s]/gu, "")) return undefined;
  return q;
}

export function normalizeDictionary(raw: Record<string, unknown>): DictionaryParams {
  const out: DictionaryParams = {};
  const q = lookup(raw.q);
  if (q) out.q = q;
  if (typeof raw.entry === "string" && /^[A-Za-z0-9]{1,32}$/.test(raw.entry)) out.entry = raw.entry;
  return { ...out, ...normalizeCursor(raw) };
}
