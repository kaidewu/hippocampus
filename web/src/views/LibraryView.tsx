import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { libraryDocumentsQueryOptions, libraryNodesQueryOptions } from "../api/library";
import { LibraryFilters, hasLibraryFilters } from "../components/LibraryFilters";
import { DocTable, NodeTable, PagedRegion } from "../components/LibraryTables";
import type { LibraryParams } from "../types/api";

const plural = (n: number, one: string, many: string) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`;

function Entities({ params, go }: { params: LibraryParams; go: (next: LibraryParams) => void }) {
  const query = useQuery(libraryNodesQueryOptions(params));
  const first = () => go({ ...params, after: undefined, before: undefined });
  return (
    <PagedRegion
      query={query}
      label="entities"
      count={(n) => plural(n, "entity", "entities")}
      pager={{ to: "/library", params }}
      hasCursor={!!(params.after || params.before)}
      filtered={hasLibraryFilters(params)}
      empty={{ plain: "No entities yet. Agents add them when they remember something.", filtered: "No entities of this type." }}
      onFirstPage={first}
      onClear={() => go({})}
    >
      {(items) => <NodeTable items={items} />}
    </PagedRegion>
  );
}

function Documents({ params, go }: { params: LibraryParams; go: (next: LibraryParams) => void }) {
  const query = useQuery(libraryDocumentsQueryOptions(params));
  const first = () => go({ ...params, after: undefined, before: undefined });
  return (
    <PagedRegion
      query={query}
      label="documents"
      count={(n) => plural(n, "document", "documents")}
      pager={{ to: "/library", params }}
      hasCursor={!!(params.after || params.before)}
      filtered={hasLibraryFilters(params)}
      empty={{ plain: "No documents yet.", filtered: "No documents match these filters." }}
      onFirstPage={first}
      onClear={() => go({ view: "documents" })}
    >
      {(items) => <DocTable items={items} />}
    </PagedRegion>
  );
}

export function LibraryView() {
  const params: LibraryParams = useSearch({ from: "/_app/library" });
  const navigate = useNavigate();
  const documents = params.view === "documents";
  const go = (next: LibraryParams) => {
    const clean = Object.fromEntries(Object.entries(next).filter(([, v]) => v !== undefined));
    void navigate({ to: "/library", search: clean as LibraryParams, replace: true });
  };

  return (
    <main className="container page library-page">
      <h1>Library</h1>
      <nav className="section-nav" aria-label="Library sections">
        <Link to="/library" search={{}} activeProps={{}} aria-current={documents ? undefined : "page"}>Entities</Link>
        <Link to="/library" search={{ view: "documents" }} activeProps={{}} aria-current={documents ? "page" : undefined}>Documents</Link>
      </nav>
      <LibraryFilters params={params} onChange={go} />
      {documents ? <Documents params={params} go={go} /> : <Entities params={params} go={go} />}
    </main>
  );
}
