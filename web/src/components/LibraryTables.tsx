import { Link } from "@tanstack/react-router";
import type { UseQueryResult } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { ApiError } from "../api/client";
import { authorLabel, handleKey, kindLabel, langName } from "../lib/format";
import type { LibraryDoc, LibraryNode, ListPage } from "../types/api";
import { DataRegion } from "./DataRegion";
import { Pager } from "./Pager";
import { TypeBadge } from "./TypeBadge";

interface PagedRegionProps<T> {
  query: UseQueryResult<ListPage<T>>;
  label: string;
  /** What loading and failure call the list, when it differs from its rows. */
  name?: string;
  count: (total: number) => string;
  pager: Omit<React.ComponentProps<typeof Pager>, "next" | "prev">;
  hasCursor: boolean;
  filtered: boolean;
  empty: { plain: string; filtered: string };
  onFirstPage: () => void;
  onClear?: () => void;
  children: (items: T[]) => ReactNode;
}

export function PagedRegion<T>({ query, label, name = label, count, pager, hasCursor, filtered, empty, onFirstPage, onClear, children }: PagedRegionProps<T>) {
  const staleLink = query.error instanceof ApiError && query.error.status === 400;
  const reset = (text: string, handler: (() => void) | undefined) =>
    handler && <button type="button" onClick={handler}>{text}</button>;
  const emptyState = hasCursor
    ? { message: `No more ${label}.`, action: reset("Back to the first page", onFirstPage) }
    : filtered
      ? { message: empty.filtered, action: reset("Clear filters", onClear) }
      : { message: empty.plain };
  return (
    <div className="results">
      <p role="status" className="muted">{query.data && !query.isError ? count(query.data.total) : ""}</p>
      {staleLink ? (
        <div className="error-state" role="alert">
          <p>This page link is no longer valid.</p>
          <button type="button" onClick={onFirstPage}>Back to the first page</button>
        </div>
      ) : (
        <DataRegion query={query} label={name} isEmpty={(d) => d.items.length === 0} empty={emptyState}>
          {(d) => (
            <>
              {children(d.items)}
              <Pager {...pager} next={d.next} prev={d.prev} />
            </>
          )}
        </DataRegion>
      )}
    </div>
  );
}

export function NodeTable({ items }: { items: LibraryNode[] }) {
  return (
    <table className="data-table">
      <thead>
        <tr><th scope="col">Name</th><th scope="col">Type</th><th scope="col">Summary</th></tr>
      </thead>
      <tbody>
        {items.map((n) => (
          <tr key={n.handle}>
            <td>
              <Link to="/nodes/$key" params={{ key: handleKey(n.handle) }} className="result-title">{n.name}</Link>
              <span className="cell-sub">{n.handle}</span>
            </td>
            <td data-label="Type"><TypeBadge type={n.node_type} /></td>
            <td data-label="Summary">{n.summary ?? "—"}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function DocTable({ items }: { items: LibraryDoc[] }) {
  return (
    <table className="data-table">
      <thead>
        <tr>
          <th scope="col">Document</th><th scope="col">Written by</th><th scope="col">Language</th>
          <th scope="col">Client</th><th scope="col">Preview</th>
        </tr>
      </thead>
      <tbody>
        {items.map((d) => (
          <tr key={d.handle}>
            <td>
              <Link to="/docs/$key" params={{ key: handleKey(d.handle) }} className="result-title">{d.date} {kindLabel(d.kind)}</Link>
              <span className="cell-sub">{d.handle}</span>
            </td>
            <td data-label="Written by">{authorLabel(d.author)}</td>
            <td data-label="Language">{langName(d.lang)}</td>
            <td data-label="Client">{d.client}</td>
            <td data-label="Preview" className="cell-read" lang={d.lang === "und" ? undefined : d.lang}>{d.preview}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
