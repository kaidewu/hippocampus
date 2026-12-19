import { useState } from "react";
import { Link } from "@tanstack/react-router";
import type { GraphNode } from "../types/api";
import { handleKey } from "../lib/format";
import { TypeBadge } from "./TypeBadge";

const byDegree = (a: GraphNode, b: GraphNode) => b.degree - a.degree || a.name.localeCompare(b.name);

export function GraphList({ nodes }: { nodes: GraphNode[] }) {
  const [open, setOpen] = useState(false);
  const rows = open ? [...nodes].sort(byDegree) : [];

  return (
    <details className="graph-list" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>List the {nodes.length} entities in view</summary>
      {open && (
        <table className="data-table">
          <caption>Entities in view, most connected first</caption>
          <thead>
            <tr><th scope="col">Entity</th><th scope="col">Type</th><th scope="col">Links</th></tr>
          </thead>
          <tbody>
            {rows.map((n) => (
              <tr key={n.handle}>
                <td>
                  <Link to="/nodes/$key" params={{ key: handleKey(n.handle) }} className="result-title">{n.name}</Link>
                  <span className="cell-sub">{n.handle}</span>
                </td>
                <td data-label="Type"><TypeBadge type={n.node_type} /></td>
                <td data-label="Links">{n.degree}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </details>
  );
}
