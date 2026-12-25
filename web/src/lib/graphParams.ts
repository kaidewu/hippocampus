import type { GraphParams } from "../types/api";
import { NODE_TYPES } from "./nodeTypes";

export function normalizeGraph(raw: Record<string, unknown>): GraphParams {
  const out: GraphParams = {};
  if (typeof raw.hide === "string") {
    const wanted = new Set(raw.hide.split(","));
    const hide = NODE_TYPES.filter((t) => t !== "Self" && wanted.has(t)).join(",");
    if (hide) out.hide = hide;
  }
  if (raw.self === "show") out.self = "show";
  if (raw.unlinked === "hide") out.unlinked = "hide";
  return out;
}
