import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useRef } from "react";
import { libraryDocumentsQueryOptions, libraryNodesQueryOptions } from "../api/library";
import { LibraryFilters, hasLibraryFilters } from "../components/LibraryFilters";
import { DocTable, NodeTable, PagedRegion } from "../components/LibraryTables";
import { normalizeLibrary } from "../lib/libraryParams";
import type { LibraryParams } from "../types/api";

const plural = (n: number, one: string, many: string) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`;

interface SectionProps {
  params: LibraryParams;
  go: (next: LibraryParams) => void;
  onTurn: () => void;
  onClear: () => void;
}

function Pages({ params, go, onTurn, onClear }: SectionProps) {
  const query = useQuery(libraryNodesQueryOptions(params));
  const first = () => {
    go({ ...params, after: undefined, before: undefined });
    onTurn();
  };
  return (
    <PagedRegion
      query={query}
      label="pages"
      count={(n) => plural(n, "page", "pages")}
      pager={{ to: "/library", params, onTurn }}
      hasCursor={!!(params.after || params.before)}
      filtered={hasLibraryFilters(params)}
      empty={{ plain: "No pages yet. Agents add them when they remember something.", filtered: "No pages of this type." }}
      onFirstPage={first}
      onClear={onClear}
    >
      {(items) => <NodeTable items={items} />}
    </PagedRegion>
  );
}

function Documents({ params, go, onTurn, onClear }: SectionProps) {
  const query = useQuery(libraryDocumentsQueryOptions(params));
  const first = () => {
    go({ ...params, after: undefined, before: undefined });
    onTurn();
  };
  return (
    <PagedRegion
      query={query}
      label="documents"
      count={(n) => plural(n, "document", "documents")}
      pager={{ to: "/library", params, onTurn }}
      hasCursor={!!(params.after || params.before)}
      filtered={hasLibraryFilters(params)}
      empty={{ plain: "No documents yet.", filtered: "No documents match these filters." }}
      onFirstPage={first}
      onClear={onClear}
    >
      {(items) => <DocTable items={items} />}
    </PagedRegion>
  );
}

export function LibraryView() {
  // The router merges the validated search over the raw one, so unknown keys come back.
  const params = normalizeLibrary(useSearch({ from: "/_app/library" }) as Record<string, unknown>);
  const navigate = useNavigate();
  const heading = useRef<HTMLHeadingElement>(null);
  const documents = params.view === "documents";
  const go = (next: LibraryParams) => {
    const clean = Object.fromEntries(Object.entries(next).filter(([, v]) => v !== undefined));
    void navigate({ to: "/library", search: clean as LibraryParams, replace: true });
  };
  const focusHeading = () => heading.current?.focus({ preventScroll: true });
  const clear = () => {
    go(documents ? { view: "documents" } : {});
    focusHeading();
  };
  const section = { params, go, onTurn: focusHeading, onClear: clear };

  return (
    <main className="container page library-page">
      <h1 tabIndex={-1} ref={heading}>Index</h1>
      <nav className="section-nav" aria-label="Index sections">
        <Link to="/library" search={{}} activeOptions={{ exact: true }} activeProps={{}} aria-current={documents ? undefined : "page"}>Pages</Link>
        <Link to="/library" search={{ view: "documents" }} activeOptions={{ exact: true }} activeProps={{}} aria-current={documents ? "page" : undefined}>Documents</Link>
      </nav>
      <LibraryFilters params={params} onChange={go} onClear={clear} />
      {documents ? <Documents {...section} /> : <Pages {...section} />}
    </main>
  );
}
