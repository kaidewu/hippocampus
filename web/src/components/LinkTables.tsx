import { Link } from "@tanstack/react-router";
import { edgeLabel, handleKey } from "../lib/format";
import type { CardEdge, LinkDir } from "../types/api";
import { TypeBadge } from "./TypeBadge";

interface Props {
  name: string;
  links: CardEdge[];
}

const CAPTIONS: Record<LinkDir, (name: string) => string> = {
  out: (name) => `Links from ${name}`,
  in: (name) => `Links to ${name}`,
};

function Table({ dir, name, rows }: { dir: LinkDir; name: string; rows: CardEdge[] }) {
  return (
    <table className="data-table">
      <caption>{CAPTIONS[dir](name)}</caption>
      <thead>
        <tr>
          <th scope="col">Relation</th><th scope="col">Entity</th><th scope="col">Type</th><th scope="col">Note</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((e) => (
          <tr key={`${e.edge_type}:${e.other_handle}`}>
            <td data-label="Relation">{edgeLabel(e.edge_type)}</td>
            <td data-label="Entity">
              <Link to="/nodes/$key" params={{ key: handleKey(e.other_handle) }} className="result-title">{e.other_name}</Link>
              <span className="cell-sub">{e.other_handle}</span>
            </td>
            <td data-label="Type"><TypeBadge type={e.other_type} /></td>
            <td data-label="Note">{e.note ?? "—"}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function LinkTables({ name, links }: Props) {
  const out = links.filter((e) => e.dir === "out");
  const incoming = links.filter((e) => e.dir === "in");
  if (links.length === 0) {
    return <p className="muted">No links yet. Agents add links when they remember how things relate.</p>;
  }
  return (
    <>
      {out.length > 0 && <Table dir="out" name={name} rows={out} />}
      {incoming.length > 0 && <Table dir="in" name={name} rows={incoming} />}
    </>
  );
}
