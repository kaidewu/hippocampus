import { useRef } from "react";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { activityFacetsOptions, activityInfiniteOptions } from "../api/activity";
import { ActivityFilters } from "../components/ActivityFilters";
import { ActivityList } from "../components/ActivityList";
import { MoreRegion } from "../components/MoreRegion";
import { hasActivityFilters, normalizeActivity } from "../lib/activityParams";
import type { ActivityPage, ActivityParams } from "../types/api";

export function ActivityView() {
  const params: ActivityParams = normalizeActivity(useSearch({ from: "/_app/activity" }));
  const navigate = useNavigate();
  const query = useInfiniteQuery(activityInfiniteOptions(params));
  const facets = useQuery(activityFacetsOptions());
  const go = (next: ActivityParams) => void navigate({ to: "/activity", search: normalizeActivity({ ...next }), replace: true });
  const filtered = hasActivityFilters(params);
  const heading = useRef<HTMLHeadingElement>(null);
  const clear = () => {
    heading.current?.focus({ preventScroll: true });
    go({});
  };

  return (
    <main className="container page">
      <h1 ref={heading} tabIndex={-1}>Activity</h1>
      <ActivityFilters params={params} facets={facets} onChange={go} onClear={clear} />
      <MoreRegion<ActivityPage, ActivityPage["items"][number]>
        query={query}
        label="activity"
        emptyMessage={filtered ? "No changes match these filters." : "Nothing saved yet. Changes show up here as agents remember."}
        emptyAction={filtered ? <button type="button" onClick={clear}>Clear filters</button> : undefined}
        moreLabel="Show older changes"
        moreError="Could not load more changes."
      >
        {(items) => <ActivityList entries={items} devices={facets.data?.devices ?? []} />}
      </MoreRegion>
    </main>
  );
}
