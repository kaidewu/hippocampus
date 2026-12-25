import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useId, type ReactNode } from "react";
import { libraryNodesQueryOptions } from "../api/library";
import { personaQueryOptions } from "../api/persona";
import { DataRegion } from "../components/DataRegion";
import { countLabel, formatWhen, handleKey, personaLabel } from "../lib/format";
import type { LivingSection } from "../types/api";

function Attribution({ updated_by: by, updated_at: at }: LivingSection) {
  const when = at === null ? null : <time dateTime={new Date(at).toISOString()}>{formatWhen(at)}</time>;
  let line: ReactNode = "Updater and date unknown.";
  if (by !== null && when) line = <>Last updated by {by}, {when}</>;
  else if (by !== null) line = <>Last updated by {by}. Date unknown.</>;
  else if (when) line = <>Last updated {when}. Updater unknown.</>;
  return <p className="persona-attribution">{line}</p>;
}

const Entry = ({ entry }: { entry: LivingSection }) => (
  <>
    <p className="persona-text">{entry.content ?? "Nothing recorded yet."}</p>
    <Attribution {...entry} />
  </>
);

function Sections({ sections }: { sections: LivingSection[] }) {
  const profile = sections.find((s) => s.section === "profile");
  return (
    <>
      {profile && (
        <section className="persona-profile" aria-labelledby="persona-profile">
          <h2 id="persona-profile">{personaLabel("profile")}</h2>
          <p className="persona-note">Agents can read this text but not change it.</p>
          <Entry entry={profile} />
        </section>
      )}
      <section className="persona-group" aria-labelledby="persona-agents">
        <h2 id="persona-agents">Context kept by agents</h2>
        <p className="persona-note">The name shown is the program that saved the last version.</p>
        {sections.filter((s) => s.section !== "profile").map((entry) => (
          <section key={entry.section} aria-labelledby={`persona-${entry.section}`}>
            <h3 id={`persona-${entry.section}`}>{personaLabel(entry.section)}</h3>
            <Entry entry={entry} />
          </section>
        ))}
      </section>
    </>
  );
}

function Recorded({ type, heading, plural }: { type: "Goal" | "Term"; heading: string; plural: string }) {
  const id = useId();
  const query = useQuery(libraryNodesQueryOptions({ type }));
  return (
    <section className="persona-list" aria-labelledby={id}>
      <h2 id={id}>{heading}</h2>
      <DataRegion query={query} label={plural} isEmpty={(d) => d.items.length === 0} empty={{ message: `No ${plural} recorded yet.` }}>
        {({ items, total, next }) => (
          <>
            <ul>
              {items.map((n) => (
                <li key={n.handle}>
                  <Link to="/nodes/$key" params={{ key: handleKey(n.handle) }}>{n.name}</Link>
                  {n.summary && <p>{n.summary}</p>}
                </li>
              ))}
            </ul>
            {next !== null && (
              <p>
                Showing {countLabel(items.length)} of {countLabel(total)}.{" "}
                <Link to="/library" search={{ type }}>All {plural} in the Index</Link>
              </p>
            )}
          </>
        )}
      </DataRegion>
    </section>
  );
}

const unrecorded = (s: LivingSection) => s.content === null && s.updated_by === null && s.updated_at === null;

export function PersonaView() {
  const query = useQuery(personaQueryOptions());
  return (
    <main className="container page persona-page">
      <h1>Living Persona</h1>
      <DataRegion
        query={query}
        label="your persona"
        isEmpty={(d) => d.sections.every(unrecorded)}
        empty={{ message: "No persona recorded yet. Agents add to it as they learn about you." }}
      >
        {({ sections }) => <Sections sections={sections} />}
      </DataRegion>
      <Recorded type="Goal" heading="Recorded goals" plural="goals" />
      <Recorded type="Term" heading="Personal terms" plural="terms" />
    </main>
  );
}
