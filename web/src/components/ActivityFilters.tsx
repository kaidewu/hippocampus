import type { UseQueryResult } from "@tanstack/react-query";
import { ENTITIES, OPS, hasActivityFilters } from "../lib/activityParams";
import { deviceLabel } from "../lib/format";
import type { ActivityFacets, ActivityParams } from "../types/api";
import { DateField } from "./DateField";

interface SelectProps {
  id: string;
  label: string;
  value: string | undefined;
  options: [string, string][];
  onPick: (value: string) => void;
  disabled?: boolean;
  describedBy?: string;
  fallback?: (value: string) => string;
}

function Select({ id, label, value, options, onPick, disabled, describedBy, fallback = String }: SelectProps) {
  const shown: [string, string][] = value && !options.some(([v]) => v === value) ? [...options, [value, fallback(value)]] : options;
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <select id={id} value={value ?? ""} disabled={disabled} aria-describedby={describedBy} onChange={(e) => onPick(e.target.value)}>
        {shown.map(([v, text]) => (
          <option key={v} value={v}>{text}</option>
        ))}
      </select>
    </div>
  );
}

interface Props {
  params: ActivityParams;
  facets: UseQueryResult<ActivityFacets>;
  onChange: (next: ActivityParams) => void;
  onClear: () => void;
}

export function ActivityFilters({ params, facets, onChange, onClear }: Props) {
  const set = (patch: Record<string, string>) => {
    const next: Record<string, string | undefined> = { ...params, ...patch };
    for (const key of Object.keys(next)) if (!next[key]) delete next[key];
    onChange(next as ActivityParams);
  };
  const loading = facets.isPending;
  const data = facets.data;
  const devices: [string, string][] = [["", loading ? "Loading…" : "Any device"], ...(data?.devices ?? []).map((d): [string, string] => [d.id, d.name ?? deviceLabel(d.id)])];
  const clients: [string, string][] = [["", loading ? "Loading…" : "Any client"], ...(data?.clients ?? []).map((c): [string, string] => [c, c])];
  const unavailable = loading || facets.isError;

  return (
    <form role="search" aria-label="Filter activity" className="filter-bar" onSubmit={(e) => e.preventDefault()}>
      <DateField id="a-from" label="From" value={params.from ?? ""} max={params.to} onCommit={(v) => set({ from: v })} />
      <DateField id="a-to" label="To" value={params.to ?? ""} min={params.from} onCommit={(v) => set({ to: v })} />
      <Select id="a-entity" label="Entity" value={params.entity} onPick={(v) => set({ entity: v })}
        options={[["", "Any entity"], ...ENTITIES]} />
      <Select id="a-op" label="Change" value={params.op} onPick={(v) => set({ op: v })}
        options={[["", "Any change"], ...OPS]} />
      <Select id="a-device" label="Device" value={params.device} disabled={unavailable} onPick={(v) => set({ device: v })} options={devices} fallback={deviceLabel} />
      <Select id="a-client" label="Client" value={params.client} disabled={unavailable} onPick={(v) => set({ client: v })} options={clients}
        describedBy="a-client-hint" />
      {hasActivityFilters(params) && (
        <button type="button" className="ghost" onClick={onClear}>Clear filters</button>
      )}
      <p id="a-client-hint" className="filter-note">Only documents, persona and conversations carry a client.</p>
      {facets.isError && (
        <div className="activity-facets-error" role="alert">
          <p>Could not load filter options.</p>
          <button type="button" onClick={() => void facets.refetch()}>Retry</button>
        </div>
      )}
    </form>
  );
}
