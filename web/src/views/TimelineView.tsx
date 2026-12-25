import { useQuery, useQueryClient, type UseQueryResult } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useEffect, useRef, type MouseEvent, type ReactNode } from "react";
import { ApiError } from "../api/client";
import { nodeQueryOptions } from "../api/nodes";
import { timelineChoicesOptions, timelineMemoriesOptions, timelinePeriodsOptions } from "../api/timeline";
import { EmptyState } from "../components/EmptyState";
import { ErrorState } from "../components/ErrorState";
import { Select } from "../components/LibraryFilters";
import { PagedRegion } from "../components/LibraryTables";
import { Skeleton } from "../components/Skeleton";
import { TimelineMemories } from "../components/TimelineMemories";
import { TimelinePeriods } from "../components/TimelinePeriods";
import { Tombstone } from "../components/Tombstone";
import { countLabel, handleKey, occurrenceLabel } from "../lib/format";
import { FILTERS, normalizeTimeline, scopeOf, type TimelineScope } from "../lib/timelineParams";
import type { TimelineChoices, TimelineParams } from "../types/api";

const GONE: Record<number, "missing" | "ambiguous" | "forgotten"> = { 400: "missing", 404: "missing", 409: "ambiguous", 410: "forgotten" };
const gone = (error: unknown) => (error instanceof ApiError ? GONE[error.status] : undefined);

const LABELS = { person: "Person", place: "Place", emotion: "Emotion", theme: "Theme" } as const;

function periodLabel(period: string): string {
  if (period === "undated") return "No date recorded";
  return period.length === 4 ? `${period}, month not recorded` : occurrenceLabel(period);
}

interface FiltersProps {
  params: TimelineParams;
  choices: UseQueryResult<TimelineChoices>;
  onPick: (patch: TimelineParams) => void;
}

function Filters({ params, choices, onPick }: FiltersProps) {
  if (choices.isError) return <ErrorState message="Could not load the filters." onRetry={() => void choices.refetch()} />;
  return (
    <>
      {FILTERS.map((filter) => {
        const label = LABELS[filter];
        const pages = (choices.data?.pages ?? []).filter((p) => p.node_type === label);
        const value = params[filter];
        // A URL key and a listed short handle may differ in length for the same page.
        const chosen = value
          ? pages.find((p) => handleKey(p.handle).startsWith(value) || value.startsWith(handleKey(p.handle)))
          : undefined;
        const options: [string, string][] = [
          ["", "Any"],
          ...pages.map((p): [string, string] => [
            p === chosen ? value! : handleKey(p.handle),
            pages.some((o) => o !== p && o.name === p.name) ? `${p.name} (${p.handle})` : p.name,
          ]),
        ];
        if (value && !chosen) options.push([value, choices.data ? "Page no longer listed" : "Loading"]);
        return (
          <Select key={filter} id={`t-${filter}`} label={label} value={value} options={options}
            onPick={(v) => onPick({ [filter]: v || undefined })} />
        );
      })}
    </>
  );
}

function Path({ scope, year, period, onZoom }: { scope: TimelineScope; year?: string; period?: string; onZoom: (e: MouseEvent) => void }) {
  const inYear = period === "undated" ? undefined : (period?.slice(0, 4) ?? year);
  const steps: { label: string; search?: TimelineScope & { year?: string } }[] = [{ label: "All years", search: scope }];
  if (inYear) steps.push({ label: inYear, search: { ...scope, year: inYear } });
  if (period) steps.push({ label: period.length === 4 ? "Month not recorded" : periodLabel(period) });
  return (
    <nav aria-label="Timeline zoom" className="timeline-path">
      <ol>
        {steps.map((step, i) => (
          <li key={step.label}>
            {i === steps.length - 1 || !step.search ? (
              <span aria-current="step">{step.label}</span>
            ) : (
              <Link to="/timeline" search={step.search} activeOptions={{ exact: true }} onClick={onZoom}>{step.label}</Link>
            )}
          </li>
        ))}
      </ol>
    </nav>
  );
}

export function TimelineView() {
  // The router merges the validated search over the raw one, so it is normalized again.
  const params = normalizeTimeline(useSearch({ from: "/_app/timeline" }) as Record<string, unknown>);
  const { node, year, period, after, before } = params;
  const scope = scopeOf(params);
  const filtered = FILTERS.some((f) => params[f]);
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const article = useQuery({ ...nodeQueryOptions(node ?? ""), enabled: !!node });
  const periods = useQuery({ ...timelinePeriodsOptions(params), enabled: !period });
  const memories = useQuery({ ...timelineMemoriesOptions(params), enabled: !!period });
  const choices = useQuery(timelineChoicesOptions(node));
  const heading = useRef<HTMLHeadingElement>(null);
  const level = period ? memories : periods;
  const lost = level.error instanceof ApiError && level.error.status !== 400 && !!gone(level.error);

  // A page in this view is gone: find out whether it is the article, and drop its name from the selects.
  useEffect(() => {
    if (!lost) return;
    void queryClient.invalidateQueries({ queryKey: ["timeline", "choices"] });
    if (node) void queryClient.invalidateQueries({ queryKey: nodeQueryOptions(node).queryKey });
  }, [lost, node, queryClient]);

  const go = (search: TimelineParams, inPlace = false) => {
    const clean = Object.fromEntries(Object.entries(search).filter(([, v]) => v !== undefined));
    void navigate({ to: "/timeline", search: clean, replace: inPlace, resetScroll: !inPlace });
  };
  const focusHeading = () => heading.current?.focus({ preventScroll: true });
  const onZoom = (e: MouseEvent) => {
    if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) focusHeading();
  };
  const clear = () => go({ node, year, period }, true);
  const clearButton = <button type="button" onClick={clear}>Clear filters</button>;

  const articleGone = node ? gone(article.error) : undefined;
  if (articleGone) {
    return (
      <main className="container page timeline-page">
        <Tombstone kind={articleGone} noun="entity" handle={`n:${node}`} back={<Link to="/library" search={{}}>Index</Link>} />
      </main>
    );
  }

  const plain = node ? "No memories are linked to this page yet." : "No memories recorded yet.";
  const noMatch = "No memories match these filters.";
  const emptyLevel = !level.isError && level.data !== undefined && ("periods" in level.data ? level.data.periods : level.data.items).length === 0;
  const filterGone = lost && filtered && (!node || (article.isSuccess && !article.isFetching));
  // One "Clear filters" at a time: the message below carries it when it explains why.
  const offeredBelow = filterGone || (filtered && emptyLevel && !after && !before);

  let body: ReactNode;
  if (node && article.isError && !article.data) {
    body = <ErrorState message="Could not load the timeline." onRetry={() => void article.refetch()} />;
  } else if (filterGone) {
    body = <EmptyState message="A page in these filters is no longer available." action={clearButton} />;
  } else if (lost && node && article.isFetching) {
    body = <Skeleton label="Loading the timeline" />;
  } else if (period) {
    body = (
      <PagedRegion
        query={memories}
        label="memories"
        name="the timeline"
        count={(n) => `${countLabel(n)} ${n === 1 ? "memory" : "memories"}`}
        pager={{ to: "/timeline", params: { ...scope, period }, onTurn: focusHeading }}
        hasCursor={!!(after || before)}
        filtered={filtered}
        empty={{ plain: "No memories in this period.", filtered: noMatch }}
        onClear={clear}
        onFirstPage={() => {
          go({ ...scope, period });
          focusHeading();
        }}
      >
        {(items) => <TimelineMemories items={items} undated={period === "undated"} />}
      </PagedRegion>
    );
  } else if (periods.isPending) {
    body = <Skeleton label="Loading the timeline" />;
  } else if (periods.isError) {
    body = <ErrorState message="Could not load the timeline." onRetry={() => void periods.refetch()} />;
  } else if (emptyLevel) {
    body = filtered
      ? <EmptyState message={noMatch} action={clearButton} />
      : <EmptyState message={year ? "No memories in this year." : plain} />;
  } else {
    body = <TimelinePeriods periods={periods.data.periods} year={year} scope={scope} onZoom={onZoom} />;
  }

  return (
    <main className="container page timeline-page">
      <h1>Memory Timeline</h1>
      {node && (
        <p className="timeline-scope">
          <span>
            Memories linked to <Link to="/nodes/$key" params={{ key: node }}>{article.data?.name ?? "this page"}</Link>
          </span>
          <Link to="/timeline" search={{ ...params, node: undefined, after: undefined, before: undefined }} replace>Show the whole wiki</Link>
        </p>
      )}
      <div className="filter-bar">
        <Filters params={params} choices={choices} onPick={(patch) => go({ ...params, ...patch, after: undefined, before: undefined }, true)} />
        {filtered && !offeredBelow && clearButton}
      </div>
      <Path scope={scope} year={year} period={period} onZoom={onZoom} />
      <h2 ref={heading} tabIndex={-1}>{period ? periodLabel(period) : (year ?? "All years")}</h2>
      {body}
    </main>
  );
}
