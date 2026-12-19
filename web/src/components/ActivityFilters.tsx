import type { UseQueryResult } from "@tanstack/react-query";
import { ENTITIES, OPS, hasActivityFilters } from "../lib/activityParams";
import type { ActivityFacets, ActivityParams } from "../types/api";

interface SelectProps {
  id: string;
  label: string;
  value: string | undefined;
  options: [string, string][];
  onPick: (value: string) => void;
  disabled?: boolean;
  hint?: string;
}

function Select({ id, label, value, options, onPick, disabled, hint }: SelectProps) {
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <select id={id} value={value ?? ""} disabled={disabled} aria-describedby={hint ? `${id}-hint` : undefined} onChange={(e) => onPick(e.target.value)}>
        {options.map(([v, text]) => (
          <option key={v} value={v}>{text}</option>
        ))}
      </select>
      {hint && <p id={`${id}-hint`} className="cell-sub">{hint}</p>}
    </div>
  );
}

interface Props {
  params: ActivityParams;
  facets: UseQueryResult<ActivityFacets>;
  onChange: (next: ActivityParams) => void;
}

export function ActivityFilters({ params, facets, onChange }: Props) {
  const set = (patch: Record<string, string>) => {
    const next: Record<string, string | undefined> = { ...params, ...patch };
    for (const key of Object.keys(next)) if (!next[key]) delete next[key];
    onChange(next as ActivityParams);
  };
  const loading = facets.isPending;
  const data = facets.data;
  const devices: [string, string][] = [["", loading ? "Loading…" : "Any device"], ...(data?.devices ?? []).map((d): [string, string] => [d.id, d.name ?? d.id])];
  const clients: [string, string][] = [["", loading ? "Loading…" : "Any client"], ...(data?.clients ?? []).map((c): [string, string] => [c, c])];
  const unavailable = loading || facets.isError;

  return (
    <form role="search" aria-label="Filter activity" className="filter-bar" onSubmit={(e) => e.preventDefault()}>
      <div className="field">
        <label htmlFor="a-from">From</label>
        <input id="a-from" type="date" value={params.from ?? ""} max={params.to || undefined} onChange={(e) => set({ from: e.target.value })} />
      </div>
      <div className="field">
        <label htmlFor="a-to">To</label>
        <input id="a-to" type="date" value={params.to ?? ""} min={params.from || undefined} onChange={(e) => set({ to: e.target.value })} />
      </div>
      <Select id="a-entity" label="Entity" value={params.entity} onPick={(v) => set({ entity: v })}
        options={[["", "Any entity"], ...ENTITIES]} />
      <Select id="a-op" label="Change" value={params.op} onPick={(v) => set({ op: v })}
        options={[["", "Any change"], ...OPS]} />
      <Select id="a-device" label="Device" value={params.device} disabled={unavailable} onPick={(v) => set({ device: v })} options={devices} />
      <Select id="a-client" label="Client" value={params.client} disabled={unavailable} onPick={(v) => set({ client: v })} options={clients}
        hint="Only documents, persona and conversations carry a client." />
      {hasActivityFilters(params) && (
        <button type="button" className="ghost" onClick={() => onChange({})}>Clear filters</button>
      )}
      {facets.isError && (
        <div className="activity-facets-error" role="alert">
          <p>Could not load filter options.</p>
          <button type="button" onClick={() => void facets.refetch()}>Retry</button>
        </div>
      )}
    </form>
  );
}
