import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { ENTITIES } from "../lib/activityParams";
import { deviceLabel, edgeLabel, formatWhen, handleKey, kindLabel, localDay } from "../lib/format";
import { typeLabel } from "../lib/nodeTypes";
import type { ActivityDevice, ActivityEntry, DocumentRef, EntityRef } from "../types/api";

const VERBS: Record<string, string> = {
  create: "created", update: "updated", add_alias: "alias added", merge: "merged", add: "added", set: "set", redact: "forgotten",
};

const noun = (entity: string): string => ENTITIES.find(([v]) => v === entity)?.[1] ?? entity;

const node = (e: EntityRef) => <Link to="/nodes/$key" params={{ key: handleKey(e.handle) }}>{e.name}</Link>;
const doc = (d: DocumentRef) => (
  <Link to="/docs/$key" params={{ key: handleKey(d.handle) }}>{d.date} {kindLabel(d.kind)}</Link>
);
const nodeOrGone = (e: EntityRef | null) => (e ? node(e) : "a forgotten entity");
const section = (s: string) => s.replace(/_/g, " ");

function sentence(e: ActivityEntry): ReactNode {
  const s = e.subject;
  if (e.forgotten || !s) {
    return `${noun(e.entity)} ${VERBS[e.op] ?? e.op}`;
  }
  switch (s.kind) {
    case "node":
      if (e.entity === "original") return <>Original text recorded for {node(s.node)}</>;
      if (e.entity === "attachment") return <>Attachment added to {node(s.node)}</>;
      if (e.entity === "node_document") return <>Linked {node(s.node)} to a document</>;
      if (e.op === "create") return <>Created entity {node(s.node)} ({typeLabel(s.node.node_type)})</>;
      if (e.op === "add_alias") return <>Alias added to {node(s.node)}</>;
      if (e.op === "merge") return <>Merged a duplicate into {node(s.node)}</>;
      return <>Updated {node(s.node)}</>;
    case "document":
      if (e.entity === "original") return <>Original text recorded for {doc(s.document)}</>;
      if (e.entity === "attachment") return <>Attachment added to {doc(s.document)}</>;
      return <>Saved {doc(s.document)}</>;
    case "link":
      return <>Linked {nodeOrGone(s.src)} {edgeLabel(s.edge_type)} {nodeOrGone(s.dst)}</>;
    case "persona":
      return `Set persona: ${section(s.section)}`;
    case "conversation":
      return <Link to="/conversations/$id" params={{ id: s.id }}>Captured a conversation</Link>;
  }
}

function groupByDay(items: ActivityEntry[]): [string, ActivityEntry[]][] {
  const groups: [string, ActivityEntry[]][] = [];
  for (const item of items) {
    const day = localDay(item.at);
    const last = groups[groups.length - 1];
    if (last && last[0] === day) last[1].push(item);
    else groups.push([day, [item]]);
  }
  return groups;
}

export function ActivityList({ entries, devices }: { entries: ActivityEntry[]; devices: ActivityDevice[] }) {
  const names = new Map(devices.map((d) => [d.id, d.name]));
  return (
    <div className="activity">
      {groupByDay(entries).map(([day, rows]) => (
        <section key={day} className="activity-day" aria-labelledby={`day-${day}`}>
          <h2 id={`day-${day}`}><time dateTime={day}>{day}</time></h2>
          <ol className="activity-rows">
            {rows.map((e, i) => (
              <li key={`${e.at}:${i}`}>
                <time dateTime={new Date(e.at).toISOString()}>{formatWhen(e.at).slice(11)}</time>
                <p className="activity-text">{sentence(e)}</p>
                <p className="cell-sub activity-meta">
                  <span>{names.get(e.device) ?? deviceLabel(e.device)}</span>
                  {e.client && <span>{e.client}</span>}
                  {e.forgotten && <span>content erased</span>}
                </p>
              </li>
            ))}
          </ol>
        </section>
      ))}
    </div>
  );
}
