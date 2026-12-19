import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { graphQueryOptions } from "../api/graph";
import { DataRegion } from "../components/DataRegion";
import { EmptyState } from "../components/EmptyState";
import { GraphCanvas } from "../components/GraphCanvas";
import { GraphFilters } from "../components/GraphFilters";
import { GraphList } from "../components/GraphList";
import { handleKey } from "../lib/format";
import { normalizeGraph } from "../lib/graphParams";
import { hiddenTypes, linksLabel, visibleGraph } from "../lib/graphModel";
import type { GraphParams } from "../types/api";

export function GraphView() {
  const params: GraphParams = useSearch({ from: "/_app/graph" });
  const navigate = useNavigate();
  const query = useQuery(graphQueryOptions());
  const { hide, self } = params;
  const data = query.data;
  const visible = useMemo(() => (data ? visibleGraph(data, hiddenTypes({ hide, self })) : null), [data, hide, self]);
  const go = (next: GraphParams) => void navigate({ to: "/graph", search: normalizeGraph({ ...next }), replace: true });
  const open = (handle: string) => void navigate({ to: "/nodes/$key", params: { key: handleKey(handle) } });

  const onlySelf = !!data && data.nodes.every((n) => n.node_type === "Self") && self !== "show";
  const none = onlySelf
    ? { message: "Only Self is here so far.", label: "Show Self", act: () => go({ ...params, self: "show" }) }
    : { message: "No entities match these filters.", label: "Show all types", act: () => go({ self }) };

  return (
    <main className="container page graph-page">
      <h1>Graph</h1>
      <div className="graph-frame">
        <GraphFilters params={params} onChange={go} />
        <DataRegion
          query={query}
          label="graph"
          isEmpty={(d) => d.nodes.length === 0}
          empty={{ message: "No entities yet. Agents add them as they remember." }}
        >
          {(d) =>
            visible && visible.nodes.length > 0 ? (
              <>
                <GraphCanvas graph={visible} onOpen={open} />
                <p className="graph-status" role="status">
                  {visible.nodes.length.toLocaleString("en")} {visible.nodes.length === 1 ? "entity" : "entities"} and {linksLabel(visible.links.length)} shown.
                  {d.total > d.nodes.length && (
                    <>
                      {" "}Showing the {d.nodes.length.toLocaleString("en")} most connected of {d.total.toLocaleString("en")} entities.{" "}
                      <Link to="/library" search={{}}>Browse every entity in the Library.</Link>
                    </>
                  )}
                </p>
                <GraphList nodes={visible.nodes} />
              </>
            ) : (
              <EmptyState message={none.message} action={<button type="button" onClick={none.act}>{none.label}</button>} />
            )
          }
        </DataRegion>
      </div>
    </main>
  );
}
