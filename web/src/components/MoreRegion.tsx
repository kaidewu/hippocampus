import type { InfiniteData, UseInfiniteQueryResult } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { EmptyState } from "./EmptyState";
import { ErrorState } from "./ErrorState";
import { Skeleton } from "./Skeleton";

interface PageLike<T> {
  items: T[];
  next: string | null;
}

interface MoreProps<P extends PageLike<T>, T> {
  query: UseInfiniteQueryResult<InfiniteData<P>>;
  label: string;
  emptyMessage: string;
  emptyAction?: ReactNode;
  moreLabel: string;
  moreError: string;
  head?: (first: P) => ReactNode;
  children: (items: T[]) => ReactNode;
}

export function MoreRegion<P extends PageLike<T>, T>({ query, label, emptyMessage, emptyAction, moreLabel, moreError, head, children }: MoreProps<P, T>) {
  if (query.isPending) return <Skeleton label={`Loading ${label}`} />;
  if (!query.data) {
    return <ErrorState message={`Could not load ${label}.`} onRetry={() => void query.refetch()} />;
  }
  const items = query.data.pages.flatMap((p) => p.items);
  if (items.length === 0) return <EmptyState message={emptyMessage} action={emptyAction} />;
  const first = query.data.pages[0];
  return (
    <>
      {head && first && head(first)}
      {children(items)}
      {query.isFetchNextPageError && (
        <ErrorState message={moreError} onRetry={() => void query.fetchNextPage()} />
      )}
      {query.hasNextPage && (
        <button type="button" className="show-more" aria-busy={query.isFetchingNextPage} disabled={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>
          {moreLabel}
        </button>
      )}
    </>
  );
}
