import type { Author, DocKind, PersonaSection, TurnRole } from "../types/api";

const languages = new Intl.DisplayNames(["en"], { type: "language" });

export function langName(code: string): string {
  if (code === "und") return "Undetermined";
  try {
    return languages.of(code) ?? code;
  } catch {
    return code;
  }
}

export const authorLabel = (author: Author): string => (author === "user" ? "You" : "Agent");

export const kindLabel = (kind: DocKind): string => kind.charAt(0).toUpperCase() + kind.slice(1);

export const handleKey = (handle: string): string => handle.slice(handle.indexOf(":") + 1);

const pad = (n: number): string => String(n).padStart(2, "0");

export function formatWhen(ms: number | null): string {
  if (ms === null) return "—";
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function durationLabel(start: number | null, end: number | null): string | null {
  if (start === null || end === null || end < start) return null;
  const minutes = Math.round((end - start) / 60_000);
  return minutes < 1 ? "under 1 min" : `${minutes} min`;
}

export function oneLine(text: string, max = 140): string {
  const flat = text.replace(/\s+/g, " ").trim();
  return flat.length > max ? `${flat.slice(0, max)}…` : flat;
}

const ROLE_LABELS: Record<TurnRole, string> = { user: "You", assistant: "Assistant", system: "System", tool: "Tool" };

export const roleLabel = (role: TurnRole): string => ROLE_LABELS[role];

export const edgeLabel = (edgeType: string): string => edgeType.replace(/_/g, " ");

export function deviceLabel(device: string): string {
  if (device === "cloud") return "Cloud";
  return /^[0-9a-f]{8}-/i.test(device) ? `Device ${device.slice(0, 8)}` : device;
}

const monthYear = new Intl.DateTimeFormat("en-GB", { month: "long", year: "numeric", timeZone: "UTC" });
const fullDay = new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "long", year: "numeric", timeZone: "UTC" });

/** A stored occurrence date at its own precision. No month or day is ever invented. */
export function occurrenceLabel(value: string): string {
  const [, year, month, day] = /^(\d{4})(?:-(\d{2})(?:-(\d{2}))?)?$/.exec(value) ?? [];
  if (year && !month) return year;
  if (year) {
    const date = new Date(0);
    date.setUTCFullYear(Number(year), Number(month) - 1, Number(day ?? 1));
    // A day past the month's end rolls over, so it is checked against what was stored.
    if (date.toISOString().startsWith(day ? value : `${value}-01`)) return (day ? fullDay : monthYear).format(date);
  }
  return `Date recorded as “${value}”`;
}

export function localDay(ms: number): string {
  return formatWhen(ms).slice(0, 10);
}

const count = new Intl.NumberFormat("en");

export const countLabel = (n: number): string => count.format(n);

const PERSONA_LABELS: Record<PersonaSection, string> = {
  profile: "Profile", identity: "Identity", ideology_values: "Values", tastes_likes: "Preferences",
  dislikes_boundaries: "Boundaries", communication_patterns: "Communication patterns",
};

export const personaLabel = (section: PersonaSection): string => PERSONA_LABELS[section];
