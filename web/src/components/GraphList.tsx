import { memo, useMemo, useState } from "react";
import { Link } from "@tanstack/react-router";
import type { GraphNode } from "../types/api";
import { handleKey } from "../lib/format";
import { TypeBadge } from "./TypeBadge";

const byDegree = (a: GraphNode, b: GraphNode) => b.degree - a.degree || a.name.localeCompare(b.name);

interface RowProps {
  node: GraphNode;
  picked: boolean;
  onShow: (handle: string) => void;
}

const Row = memo(function Row({ node, picked, onShow }: RowProps) {
  return (
    <tr>
      <td>
        <Link to="/nodes/$key" params={{ key: handleKey(node.handle) }} className="result-title">{node.name}</Link>
        <span className="cell-sub">{node.handle}</span>
      </td>
      <td data-label="Type"><TypeBadge type={node.node_type} /></td>
      <td data-label="Links">{node.degree}</td>
      <td>
        <button type="button" className="ghost" aria-label={`Show ${node.name} in graph`} aria-pressed={picked} onClick={() => onShow(node.handle)}>
          Show in graph
        </button>
      </td>
    </tr>
  );
});

interface Props {
  nodes: GraphNode[];
  picked?: string;
  /** Must be stable, or every row renders again. */
  onShow: (handle: string) => void;
}

export function GraphList({ nodes, picked, onShow }: Props) {
  const [open, setOpen] = useState(false);
  const rows = useMemo(() => (open ? [...nodes].sort(byDegree) : []), [open, nodes]);

  return (
    <details className="graph-list" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>List the {nodes.length} entities in view</summary>
      {open && (
        <table className="data-table">
          <caption>Entities in view, most connected first. Links counts every stored link.</caption>
          <thead>
            <tr><th scope="col">Entity</th><th scope="col">Type</th><th scope="col">Links</th><th scope="col">Graph</th></tr>
          </thead>
          <tbody>
            {rows.map((n) => (
              <Row key={n.handle} node={n} picked={n.handle === picked} onShow={onShow} />
            ))}
          </tbody>
        </table>
      )}
    </details>
  );
}
