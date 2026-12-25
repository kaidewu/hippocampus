import { NODE_TYPES, typeLabel } from "../lib/nodeTypes";
import { kindLabel } from "../lib/format";
import { DateField } from "./DateField";
import type { LibraryParams } from "../types/api";

const KINDS = ["reflection", "journal", "analysis"] as const;

export const hasLibraryFilters = (p: LibraryParams): boolean =>
  p.view === "documents" ? !!(p.kind || p.author || p.from || p.to) : !!p.type;

interface SelectProps {
  id: string;
  label: string;
  value: string | undefined;
  options: [string, string][];
  onPick: (value: string) => void;
}

export function Select({ id, label, value, options, onPick }: SelectProps) {
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <select id={id} value={value ?? ""} onChange={(e) => onPick(e.target.value)}>
        {options.map(([v, text]) => (
          <option key={v} value={v}>{text}</option>
        ))}
      </select>
    </div>
  );
}

interface LibraryFiltersProps {
  params: LibraryParams;
  onChange: (next: LibraryParams) => void;
  onClear: () => void;
}

export function LibraryFilters({ params, onChange, onClear }: LibraryFiltersProps) {
  const set = (patch: Record<string, string>) => {
    const next: Record<string, string | undefined> = { ...params, ...patch };
    delete next.after;
    delete next.before;
    for (const key of Object.keys(next)) if (!next[key]) delete next[key];
    onChange(next as LibraryParams);
  };
  const documents = params.view === "documents";

  return (
    <div className="filter-bar">
      {documents ? (
        <>
          <Select id="l-kind" label="Kind" value={params.kind} onPick={(v) => set({ kind: v })}
            options={[["", "All kinds"], ...KINDS.map((k): [string, string] => [k, kindLabel(k)])]} />
          <Select id="l-author" label="Written by" value={params.author} onPick={(v) => set({ author: v })}
            options={[["", "Anyone"], ["user", "You"], ["agent", "An agent"]]} />
          <DateField id="l-from" label="From" value={params.from ?? ""} max={params.to} onCommit={(v) => set({ from: v })} />
          <DateField id="l-to" label="To" value={params.to ?? ""} min={params.from} onCommit={(v) => set({ to: v })} />
          <Select id="l-sort" label="Sort" value={params.sort} onPick={(v) => set({ sort: v })}
            options={[["", "Newest first"], ["oldest", "Oldest first"]]} />
        </>
      ) : (
        <>
          <Select id="l-type" label="Type" value={params.type} onPick={(v) => set({ type: v })}
            options={[["", "All types"], ...NODE_TYPES.map((t): [string, string] => [t, typeLabel(t)])]} />
          <Select id="l-sort" label="Sort" value={params.sort} onPick={(v) => set({ sort: v })}
            options={[["", "Name A–Z"], ["newest", "Newest first"], ["oldest", "Oldest first"]]} />
        </>
      )}
      {hasLibraryFilters(params) && (
        <button type="button" className="ghost" onClick={onClear}>
          Clear filters
        </button>
      )}
    </div>
  );
}
