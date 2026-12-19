import type { GraphParams, NodeType } from "../types/api";
import { normalizeGraph } from "../lib/graphParams";
import { NODE_TYPES } from "../lib/nodeTypes";
import { TypeBadge } from "./TypeBadge";

const FILTERABLE = NODE_TYPES.filter((t) => t !== "Self");

export function GraphFilters({ params, onChange }: { params: GraphParams; onChange: (next: GraphParams) => void }) {
  const hidden = new Set(params.hide ? params.hide.split(",") : []);
  const toggle = (type: NodeType) => {
    const next = new Set(hidden);
    if (!next.delete(type)) next.add(type);
    onChange(normalizeGraph({ ...params, hide: [...next].join(",") }));
  };
  const showSelf = (on: boolean) => onChange(normalizeGraph({ ...params, self: on ? "show" : "" }));

  return (
    <div className="graph-filters glass">
      <fieldset>
        <legend>Types</legend>
        {FILTERABLE.map((type) => (
          <label key={type} className="graph-filter">
            <input type="checkbox" checked={!hidden.has(type)} onChange={() => toggle(type)} />
            <TypeBadge type={type} />
          </label>
        ))}
      </fieldset>
      <label className="graph-filter">
        <input type="checkbox" checked={params.self === "show"} onChange={(e) => showSelf(e.target.checked)} />
        Show Self
      </label>
      {params.hide && (
        <button type="button" className="ghost" onClick={() => onChange(normalizeGraph({ ...params, hide: "" }))}>
          Show all types
        </button>
      )}
    </div>
  );
}
