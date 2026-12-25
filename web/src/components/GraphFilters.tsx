import { useState } from "react";
import type { GraphParams, NodeType } from "../types/api";
import { normalizeGraph } from "../lib/graphParams";
import { NODE_TYPES } from "../lib/nodeTypes";
import { TypeBadge } from "./TypeBadge";

const FILTERABLE = NODE_TYPES.filter((t) => t !== "Self");

interface Props {
  params: GraphParams;
  onChange: (next: GraphParams) => void;
  /** Set while in Focus: the type of the focused page. */
  focusType?: NodeType;
}

export function GraphFilters({ params, onChange, focusType }: Props) {
  const hidden = new Set(params.hide ? params.hide.split(",") : []);
  const toggle = (type: NodeType) => {
    const next = new Set(hidden);
    if (!next.delete(type)) next.add(type);
    onChange(normalizeGraph({ ...params, hide: [...next].join(",") }));
  };
  const showSelf = (on: boolean) => onChange(normalizeGraph({ ...params, self: on ? "show" : "" }));
  // Decided once: resizing must not reopen or close a panel the reader has set.
  const [open] = useState(() => window.matchMedia?.("(min-width: 64rem)").matches ?? true);

  return (
    <details className="graph-filters" open={open}>
      <summary>{hidden.size ? `Types, ${hidden.size} hidden` : "Types"}</summary>
      <div className="graph-filters-body">
        <fieldset>
          <legend className="visually-hidden">Types</legend>
          {FILTERABLE.map((type) => (
            <label key={type} className="graph-filter">
              <input type="checkbox" checked={!hidden.has(type)} disabled={type === focusType} onChange={() => toggle(type)} />
              <TypeBadge type={type} />
            </label>
          ))}
        </fieldset>
        <label className="graph-filter">
          <input type="checkbox" checked={params.self === "show"} disabled={focusType === "Self"} onChange={(e) => showSelf(e.target.checked)} />
          Show Self
        </label>
        <label className="graph-filter">
          <input
            type="checkbox"
            checked={params.unlinked === "hide"}
            disabled={!!focusType}
            onChange={(e) => onChange(normalizeGraph({ ...params, unlinked: e.target.checked ? "hide" : "" }))}
          />
          Hide entities with no links in view
        </label>
        {focusType && <p className="graph-filters-note">The focused page's type stays on. Filter changes last until you leave focus.</p>}
        {params.hide && (
          <button type="button" className="ghost" onClick={() => onChange(normalizeGraph({ ...params, hide: "" }))}>
            Show all types
          </button>
        )}
      </div>
    </details>
  );
}
