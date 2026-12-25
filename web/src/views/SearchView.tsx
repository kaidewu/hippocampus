import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { useRef } from "react";
import { facetsQueryOptions, searchQueryOptions } from "../api/search";
import { AgentLens } from "../components/AgentLens";
import { DataRegion } from "../components/DataRegion";
import { FilterBar, hasDocFilters, hasFilters } from "../components/FilterBar";
import { DocList, EntityList } from "../components/SearchResults";
import type { SearchParams, SearchResponse } from "../types/api";

// Mirrors WEB_MAX_NODES and WEB_MAX_DOCS on the server.
const LIST_CAP = 50;

const SEMANTIC_NOTE = {
  pending: "Meaning search is still indexing, so only words and connections were used.",
  off: "Meaning search is not available, so only words and connections were used.",
  on: "",
} as const;

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

function limitNote({ nodes, docs, beyond_caps }: SearchResponse): string {
  const narrow = "Use more specific words or a filter.";
  if (beyond_caps > 0) {
    return `At least ${plural(beyond_caps, "more match is", "more matches are")} not listed. ${narrow}`;
  }
  if (nodes.length < LIST_CAP && docs.length < LIST_CAP) return "";
  return `There may be more matches than the ${LIST_CAP} listed. ${narrow}`;
}

function statusText(data: SearchResponse): string {
  const { nodes, docs, semantic } = data;
  const counts =
    nodes.length + docs.length === 0
      ? "No matches."
      : `${plural(nodes.length, "page")} and ${plural(docs.length, "source document")}.`;
  return [counts, limitNote(data), SEMANTIC_NOTE[semantic]].filter(Boolean).join(" ");
}

export function SearchView() {
  const params: SearchParams = useSearch({ from: "/_app/search" });
  const navigate = useNavigate();
  const search = useQuery(searchQueryOptions(params));
  const facets = useQuery(facetsQueryOptions());
  const heading = useRef<HTMLHeadingElement>(null);

  const go = (next: SearchParams, replace?: boolean) => void navigate({ to: "/search", search: next, replace });
  const clear = () => {
    go({ q: params.q });
    heading.current?.focus();
  };

  return (
    <main className="container page search-page">
      <h1 ref={heading} tabIndex={-1}>Search</h1>
      <FilterBar params={params} facets={facets} onChange={go} onClear={clear} />
      {params.q && (
        <div className="results">
          <p role="status" className="muted">{search.isSuccess && statusText(search.data)}</p>
          {search.isSuccess && <AgentLens params={params} />}
          <DataRegion
            query={search}
            label="results"
            isEmpty={(d) => d.nodes.length + d.docs.length === 0}
            empty={{
              message: hasFilters(params)
                ? `Nothing matches “${params.q}” with these filters.`
                : `Nothing matches “${params.q}”. Try a name, a place, or the words you would use in Spanish.`,
              action: hasFilters(params) ? <button type="button" onClick={clear}>Clear filters</button> : undefined,
            }}
          >
            {(d) => (
              <div className="result-sections">
                <section>
                  <h2>Pages <span className="count">{d.nodes.length}</span></h2>
                  <EntityList nodes={d.nodes} filtered={Boolean(params.type)} />
                </section>
                <section>
                  <h2>Source documents <span className="count">{d.docs.length}</span></h2>
                  <DocList docs={d.docs} filtered={hasDocFilters(params)} />
                </section>
              </div>
            )}
          </DataRegion>
        </div>
      )}
    </main>
  );
}
