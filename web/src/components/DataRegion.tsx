import type { UseQueryResult } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { EmptyState } from "./EmptyState";
import { ErrorState } from "./ErrorState";
import { Skeleton } from "./Skeleton";

interface DataRegionProps<T> {
  query: UseQueryResult<T>;
  label: string;
  isEmpty: (data: T) => boolean;
  empty: { message: string; action?: ReactNode };
  children: (data: T) => ReactNode;
}

export function DataRegion<T>({ query, label, isEmpty, empty, children }: DataRegionProps<T>) {
  if (query.isPending) return <Skeleton label={`Loading ${label}`} />;
  if (query.isError) return <ErrorState message={`Could not load ${label}.`} onRetry={() => void query.refetch()} />;
  if (isEmpty(query.data)) return <EmptyState {...empty} />;
  return <>{children(query.data)}</>;
}
