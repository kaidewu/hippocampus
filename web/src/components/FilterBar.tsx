import type { UseQueryResult } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { NODE_TYPES, typeLabel } from "../lib/nodeTypes";
import { langName } from "../lib/format";
import type { Author, NodeType, SearchFacets, SearchParams } from "../types/api";

interface FilterBarProps {
  params: SearchParams;
  facets: UseQueryResult<SearchFacets>;
  onChange: (params: SearchParams) => void;
}

const FILTER_KEYS = ["type", "from", "to", "lang", "author", "client"] as const;

export const hasFilters = (p: SearchParams): boolean => FILTER_KEYS.some((k) => p[k]);

interface SelectProps {
  id: string;
  label: string;
  value: string | undefined;
  any: string;
  options: { value: string; label: string }[];
  onPick: (value: string) => void;
  disabled?: boolean;
}

function Select({ id, label, value, any, options, onPick, disabled }: SelectProps) {
  const shown = value && !options.some((o) => o.value === value) ? [...options, { value, label: value }] : options;
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <select id={id} value={value ?? ""} disabled={disabled} onChange={(e) => onPick(e.target.value)}>
        <option value="">{any}</option>
        {shown.map((o) => (
          <option key={o.value} value={o.value}>{o.label}</option>
        ))}
      </select>
    </div>
  );
}

export function FilterBar({ params, facets, onChange }: FilterBarProps) {
  const set = (patch: Partial<Record<(typeof FILTER_KEYS)[number], string>>) => {
    const next: Record<string, string | undefined> = { ...params, ...patch };
    for (const key of FILTER_KEYS) if (!next[key]) delete next[key];
    onChange(next as unknown as SearchParams);
  };

  const data = facets.data;
  const facetAny = (empty: boolean, what: string): string =>
    facets.isPending ? "Loading…" : !facets.isError && empty ? "None yet" : `Any ${what}`;
  const facetDisabled = (empty: boolean) => facets.isPending || facets.isError || empty;
  const noClients = !!data && data.clients.length === 0;
  const noLangs = !!data && data.langs.length === 0;

  const typeOptions = NODE_TYPES.map((t: NodeType) => ({ value: t, label: typeLabel(t) }));
  const langOptions = (data?.langs ?? []).map((l) => ({ value: l, label: l === "und" ? langName(l) : `${langName(l)} (${l})` }));
  const clientOptions = (data?.clients ?? []).map((c) => ({ value: c, label: c }));

  let facetNote: ReactNode = null;
  if (facets.isError) {
    facetNote = (
      <p className="filter-note">
        Could not load filter values.{" "}
        <button type="button" className="ghost" onClick={() => void facets.refetch()}>Retry</button>
      </p>
    );
  }

  return (
    <div className="filter-bar">
      <fieldset>
        <legend>Entities</legend>
        <Select id="f-type" label="Type" value={params.type} any="Any type" options={typeOptions} onPick={(v) => set({ type: v })} />
      </fieldset>
      <fieldset>
        <legend>Documents</legend>
        <div className="field">
          <label htmlFor="f-from">From</label>
          <input id="f-from" type="date" value={params.from ?? ""} max={params.to || undefined} onChange={(e) => set({ from: e.target.value })} />
        </div>
        <div className="field">
          <label htmlFor="f-to">To</label>
          <input id="f-to" type="date" value={params.to ?? ""} min={params.from || undefined} onChange={(e) => set({ to: e.target.value })} />
        </div>
        <Select id="f-lang" label="Language" value={params.lang} any={facetAny(noLangs, "language")} options={langOptions} disabled={facetDisabled(noLangs)} onPick={(v) => set({ lang: v })} />
        <Select id="f-author" label="Written by" value={params.author} any="Anyone" options={[{ value: "user", label: "You" }, { value: "agent", label: "An agent" }] satisfies { value: Author; label: string }[]} onPick={(v) => set({ author: v })} />
        <Select id="f-client" label="Client" value={params.client} any={facetAny(noClients, "client")} options={clientOptions} disabled={facetDisabled(noClients)} onPick={(v) => set({ client: v })} />
      </fieldset>
      {facetNote}
      {hasFilters(params) && (
        <button type="button" className="ghost" onClick={() => set({ type: "", from: "", to: "", lang: "", author: "", client: "" })}>
          Clear filters
        </button>
      )}
    </div>
  );
}
