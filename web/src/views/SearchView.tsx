import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { facetsQueryOptions, searchQueryOptions } from "../api/search";
import { DataRegion } from "../components/DataRegion";
import { FilterBar, hasFilters } from "../components/FilterBar";
import { DocList, EntityList } from "../components/SearchResults";
import { SearchForm } from "../components/SearchForm";
import type { SearchParams, SearchResponse } from "../types/api";

const SEMANTIC_NOTE = {
  pending: "Meaning search is still indexing; showing keyword matches.",
  off: "Meaning search is off; showing keyword matches.",
  on: "",
} as const;

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

function statusText(data: SearchResponse): string {
  const counts = `${plural(data.nodes.length, "entity", "entities")} and ${plural(data.docs.length, "document", "documents")}`;
  return [counts, SEMANTIC_NOTE[data.semantic]].filter(Boolean).join(". ");
}

export function SearchView() {
  const params: SearchParams = useSearch({ from: "/_app/search" });
  const navigate = useNavigate();
  const search = useQuery(searchQueryOptions(params));
  const facets = useQuery(facetsQueryOptions());

  const go = (next: SearchParams, replace: boolean) => void navigate({ to: "/search", search: next, replace });
  const clear = () => go({ q: params.q }, true);

  return (
    <main className="container page search-page">
      <h1>Search</h1>
      <SearchForm key={params.q} query={params.q} onSubmit={(q) => go({ ...params, q }, false)} />
      <FilterBar params={params} facets={facets} onChange={(next) => go(next, true)} />
      {!params.q ? (
        <p className="muted">Search people, places, moments and your own words, in English or Spanish.</p>
      ) : (
        <div className="results" aria-busy={search.isPlaceholderData}>
          {search.data && !search.isError && search.data.nodes.length + search.data.docs.length > 0 && (
            <p role="status" className="muted">{statusText(search.data)}</p>
          )}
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
              <>
                <div className="result-sections">
                  <section>
                    <h2>Entities <span className="count">{d.nodes.length}</span></h2>
                    <EntityList nodes={d.nodes} />
                  </section>
                  <section>
                    <h2>Documents <span className="count">{d.docs.length}</span></h2>
                    <DocList docs={d.docs} />
                  </section>
                </div>
                {d.beyond_caps > 0 && (
                  <p className="muted">{d.beyond_caps} more matches not shown. Add a filter to narrow them.</p>
                )}
              </>
            )}
          </DataRegion>
        </div>
      )}
    </main>
  );
}
