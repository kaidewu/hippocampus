import { Link } from "@tanstack/react-router";
import { handleKey, kindLabel, langName, localDay, occurrenceLabel } from "../lib/format";
import type { TimelineMemory } from "../types/api";

function heading(value: string): string {
  const label = occurrenceLabel(value);
  if (label.startsWith("Date recorded")) return label;
  if (value.length === 4) return `${label}, month not recorded`;
  return value.length === 7 ? `${label}, day not recorded` : label;
}

/** Runs of the same stored date; the list already arrives in order. */
function byDate(items: TimelineMemory[]): [string, TimelineMemory[]][] {
  const groups: [string, TimelineMemory[]][] = [];
  for (const item of items) {
    const date = item.occurred_at ?? "";
    const last = groups.at(-1);
    if (last && last[0] === date) last[1].push(item);
    else groups.push([date, [item]]);
  }
  return groups;
}

function Entries({ items }: { items: TimelineMemory[] }) {
  return (
    <ul className="timeline-entries">
      {items.map((m) => (
        <li key={m.handle}>
          <p className="timeline-excerpt" lang={m.lang === "und" ? undefined : m.lang}>{m.preview}</p>
          <Link to="/docs/$key" params={{ key: handleKey(m.handle) }} className="timeline-source">
            {kindLabel(m.kind)}, {m.occurred_at ? occurrenceLabel(m.occurred_at) : "no date recorded"}
          </Link>
          <p className="conversation-meta">
            <span>Saved {localDay(m.saved_at)}</span>
            <span>{m.author === "user" ? "In my words" : "Written by an agent"}</span>
            <span>{langName(m.lang)}</span>
            <span>Saved from {m.client}</span>
            <span>{m.handle}</span>
          </p>
        </li>
      ))}
    </ul>
  );
}

export function TimelineMemories({ items, undated }: { items: TimelineMemory[]; undated: boolean }) {
  if (undated) return <Entries items={items} />;
  return (
    <>
      {byDate(items).map(([date, group]) => (
        <section key={date} className="timeline-day">
          <h3>{heading(date)}</h3>
          <Entries items={group} />
        </section>
      ))}
    </>
  );
}
