import { Link } from "@tanstack/react-router";
import { edgeLabel, handleKey } from "../lib/format";
import type { Relation, Step } from "../lib/graphFocus";
import type { GraphNode } from "../types/api";
import { GraphFind } from "./GraphFind";
import { TypeBadge } from "./TypeBadge";

export type PathEnd = "from" | "to";

const ENDS: [PathEnd, string][] = [["from", "From"], ["to", "To"]];

interface Props {
  nodes: GraphNode[];
  from?: GraphNode;
  to?: GraphNode;
  steps: Step[] | null;
  partial: boolean;
  onChoose: (end: PathEnd, handle: string) => void;
  onClose: () => void;
  onInspect: (relation: Relation) => void;
}

/** Names of the path pages, with the handle added where two of them match. */
function namer(nodes: GraphNode[], steps: Step[]) {
  const byHandle = new Map(nodes.map((n) => [n.handle, n]));
  const route = steps.length ? [steps[0]!.from, ...steps.map((s) => s.to)] : [];
  const names = route.map((h) => byHandle.get(h)?.name);
  const name = (handle: string) => {
    const found = byHandle.get(handle)?.name ?? handle;
    return names.indexOf(found) === names.lastIndexOf(found) ? found : `${found} (${handle})`;
  };
  return { byHandle, name };
}

export function GraphPath({ nodes, from, to, steps, partial, onChoose, onClose, onInspect }: Props) {
  const { byHandle, name } = namer(nodes, steps ?? []);
  const chosen = { from, to };
  const hidden = [from, to].find((n) => n && !byHandle.has(n.handle));
  const found = steps && steps.length > 0 ? steps : null;

  let status: string;
  if (!from || !to) status = "Choose two pages in this view.";
  else if (from.handle === to.handle) status = "From and To are the same page. Choose two different pages.";
  else if (found) status = `A shortest path from ${name(from.handle)} to ${name(to.handle)}: ${found.length} ${found.length === 1 ? "step" : "steps"}.`;
  else if (hidden) status = `No path in this view. ${hidden.name} is hidden by the filters or the focus.`;
  else if (partial) status = "No path in this view. Filters, focus or the snapshot limit may hide a connection.";
  else status = "No path in this view. Every entity is shown.";

  return (
    <section className="graph-path" aria-labelledby="graph-path-title">
      <div className="graph-path-head">
        <h2 id="graph-path-title">Connection Explorer</h2>
        <button type="button" className="ghost" onClick={onClose}>Close</button>
      </div>
      <p className="graph-path-status" role="status">{status}</p>
      <div className="graph-path-ends">
        {ENDS.map(([end, label]) => {
          const page = chosen[end];
          return (
            <div key={end} className="graph-path-end" data-end={end}>
              <GraphFind label={label} nodes={nodes} onPick={(handle) => onChoose(end, handle)} />
              <p className="graph-path-chosen">
                {page ? <><span>{byHandle.has(page.handle) ? name(page.handle) : page.name}</span> <TypeBadge type={page.node_type} /></> : "No page chosen"}
              </p>
            </div>
          );
        })}
      </div>
      {found && (
        <>
          <p className="graph-path-note">Each sentence keeps its stored direction, even where the path crosses it backwards.</p>
          <ol>
            {found.map((step) => (
              <li key={step.to}>
                <p>
                  {name(step.from)} to <Link to="/nodes/$key" params={{ key: handleKey(step.to) }}>{name(step.to)}</Link>{" "}
                  <TypeBadge type={byHandle.get(step.to)!.node_type} />
                </p>
                <ul>
                  {step.relations.map((r) => {
                    const sentence = `${name(r.from)} ${edgeLabel(r.edge_type)} ${name(r.to)}`;
                    return (
                      <li key={`${r.from} ${r.edge_type}`}>
                        <span>{sentence}.</span>
                        <button type="button" className="graph-path-source" aria-label={`Source: ${sentence}`} onClick={() => onInspect(r)}>Source</button>
                      </li>
                    );
                  })}
                </ul>
              </li>
            ))}
          </ol>
        </>
      )}
    </section>
  );
}
