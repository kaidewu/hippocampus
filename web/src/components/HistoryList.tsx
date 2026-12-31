import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { deviceLabel, edgeLabel, formatWhen, handleKey, kindLabel, langName, localDay } from "../lib/format";
import { typeLabel } from "../lib/nodeTypes";
import type { EntityRef, HistoryEntry, OriginalField } from "../types/api";

const FIELD_LABELS: Record<OriginalField, string> = {
  name: "name", summary: "summary", note: "note", note_merged: "merged note", text: "text",
};

const entityLink = (e: EntityRef) => (
  <Link to="/nodes/$key" params={{ key: handleKey(e.handle) }}>{e.name}</Link>
);

function sentence(entry: HistoryEntry): { text: ReactNode; extra?: string } {
  switch (entry.kind) {
    case "created": {
      const dated = localDay(entry.created_at) !== localDay(entry.at) ? `, dated ${localDay(entry.created_at)}` : "";
      return { text: `Created as ${entry.name} (${typeLabel(entry.node_type)})${dated}`, extra: entry.summary ?? undefined };
    }
    case "summary_set":
      return { text: "Summary set", extra: entry.summary };
    case "alias_added":
      return { text: `Alias added: ${entry.alias}` };
    case "merged":
      return { text: "Merged with a duplicate" };
    case "document_linked":
      return {
        text: entry.document ? (
          <>Linked to <Link to="/docs/$key" params={{ key: handleKey(entry.document.handle) }}>{entry.document.date} {kindLabel(entry.document.kind)}</Link></>
        ) : "Linked to a document that was later forgotten",
      };
    case "link_created": {
      const label = edgeLabel(entry.edge_type);
      const { other } = entry;
      if (!other) return { text: "Link added to a forgotten entity", extra: entry.note ?? undefined };
      return {
        text: entry.dir === "out"
          ? <>Link added: {label} {entityLink(other)}</>
          : <>Link added from {entityLink(other)}: {label}</>,
        extra: entry.note ?? undefined,
      };
    }
    case "link_note_set":
      return { text: `Link note set: ${entry.note}` };
    case "original_set":
      return { text: `Original ${FIELD_LABELS[entry.field]} recorded (${langName(entry.lang)})` };
    case "attachment_added":
      return { text: "Attachment added" };
    case "closed":
      return { text: "Closed" };
    case "reopened":
      return { text: "Reopened" };
  }
}

export function HistoryList({ entries }: { entries: HistoryEntry[] }) {
  return (
    <ol className="history">
      {entries.map((entry, i) => {
        const { text, extra } = sentence(entry);
        return (
          <li key={`${entry.at}:${i}`}>
            <time dateTime={new Date(entry.at).toISOString()}>{formatWhen(entry.at)}</time>
            <p className="history-text">{text}</p>
            {extra && <p className="reader-short muted">{extra}</p>}
            <p className="cell-sub">
              {deviceLabel(entry.device)}
              {entry.merged && <span className="history-merged">From a merged duplicate</span>}
            </p>
          </li>
        );
      })}
    </ol>
  );
}
