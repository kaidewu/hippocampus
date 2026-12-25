import type { SearchParams } from "../types/api";
import { hasDocFilters } from "./FilterBar";

function lead(params: SearchParams): string {
  const pages = Boolean(params.type);
  const docs = hasDocFilters(params);
  if (!pages && !docs) {
    return "No filters are on. With the same words, an agent's search on this server ranks pages and documents in this order.";
  }
  const kind = pages && docs ? "pages and documents" : pages ? "pages" : "documents";
  return `Filters are on. Agents search without them, so this list can leave out ${kind} an agent could retrieve, and show some it would not.`;
}

export function AgentLens({ params }: { params: SearchParams }) {
  return (
    <section className="agent-lens" aria-labelledby="agent-lens-h">
      <h2 id="agent-lens-h">Agent Lens</h2>
      <p>
        {lead(params)} Agents choose their own words, may search a copy on your computer, and receive a different amount of
        text. This is not a record of what an agent read.
      </p>
    </section>
  );
}
