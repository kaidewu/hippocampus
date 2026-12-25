import type { CardEdge } from "../types/api";

export type Segment = string | { text: string; handle: string };

const MIN_LENGTH = 2;
const escape = (s: string): string => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const length = (s: string): number => [...s].length;

function handlesByName(links: CardEdge[]): Map<string, Set<string>> {
  const byName = new Map<string, Set<string>>();
  for (const { other_name, other_handle } of links) {
    const handles = byName.get(other_name) ?? new Set<string>();
    handles.add(other_handle);
    byName.set(other_name, handles);
  }
  return byName;
}

export function duplicateNames(links: CardEdge[], reserved: string[]): Set<string> {
  const taken = new Set(reserved);
  const duplicates = new Set<string>();
  for (const [name, handles] of handlesByName(links)) {
    if (handles.size > 1 || taken.has(name)) duplicates.add(name);
  }
  return duplicates;
}

export function linkSummary(summary: string, links: CardEdge[], reserved: string[]): Segment[] {
  const byName = handlesByName(links);
  const blocked = new Set([...duplicateNames(links, reserved), ...reserved].filter((n) => n.trim() !== ""));
  const linkable = new Map<string, string>();
  for (const [name, handles] of byName) {
    const handle = handles.values().next().value;
    if (handle !== undefined && !blocked.has(name) && name.trim() !== "" && length(name) >= MIN_LENGTH) {
      linkable.set(name, handle);
    }
  }
  if (linkable.size === 0) return [summary];

  const alternatives = [...linkable.keys(), ...blocked]
    .sort((a, b) => length(b) - length(a) || a.localeCompare(b))
    .map(escape);
  const pattern = new RegExp(`(?<![\\p{L}\\p{N}\\p{M}])(?:${alternatives.join("|")})(?![\\p{L}\\p{N}\\p{M}])`, "gu");

  const segments: Segment[] = [];
  const linked = new Set<string>();
  let cursor = 0;
  for (const match of summary.matchAll(pattern)) {
    const handle = linkable.get(match[0]);
    if (handle === undefined || linked.has(handle)) continue;
    linked.add(handle);
    const before = summary.slice(cursor, match.index);
    if (before) segments.push(before);
    segments.push({ text: match[0], handle });
    cursor = match.index + match[0].length;
  }
  const rest = summary.slice(cursor);
  if (rest || segments.length === 0) segments.push(rest);
  return segments;
}
