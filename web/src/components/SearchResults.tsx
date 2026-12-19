import { Link } from "@tanstack/react-router";
import { authorLabel, handleKey, kindLabel, langName } from "../lib/format";
import type { SearchDoc, SearchNode } from "../types/api";
import { TypeBadge } from "./TypeBadge";

const SHOWN = 5;

function Names({ label, items }: { label?: string; items: string[] }) {
  if (items.length === 0) return null;
  const extra = items.length - SHOWN;
  return (
    <p className="result-names">
      {label && <span>{label} </span>}
      {items.slice(0, SHOWN).join(", ")}
      {extra > 0 && ` +${extra}`}
    </p>
  );
}

export function EntityList({ nodes }: { nodes: SearchNode[] }) {
  if (nodes.length === 0) return <p className="muted">No entities match.</p>;
  return (
    <ol className="result-list">
      {nodes.map((n) => (
        <li key={n.handle} className="result-row">
          <TypeBadge type={n.node_type} />
          <Link to="/nodes/$key" params={{ key: handleKey(n.handle) }} className="result-title">{n.name}</Link>
          <span className="result-handle">{n.handle}</span>
          <Names label="aka" items={n.aliases} />
          {n.summary && <p className="result-summary">{n.summary}</p>}
        </li>
      ))}
    </ol>
  );
}

export function DocList({ docs }: { docs: SearchDoc[] }) {
  if (docs.length === 0) return <p className="muted">No documents match.</p>;
  return (
    <ol className="result-list">
      {docs.map((d) => (
        <li key={d.handle} className="result-row">
          <Link to="/docs/$key" params={{ key: handleKey(d.handle) }} className="result-title">
            {d.date} {kindLabel(d.kind)}
          </Link>
          <p className="result-meta">
            <span>{langName(d.lang)}</span>
            <span>{authorLabel(d.author)}</span>
            <span>{d.client}</span>
            <span>{d.handle}</span>
          </p>
          <p className="result-excerpt" lang={d.lang === "und" ? undefined : d.lang}>{d.excerpt}</p>
          <Names items={d.node_names} />
        </li>
      ))}
    </ol>
  );
}
