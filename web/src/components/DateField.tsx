import { useRef, useState } from "react";
import { validDate } from "../lib/searchParams";

interface DateFieldProps {
  id: string;
  label: string;
  value: string;
  min?: string;
  max?: string;
  onCommit: (value: string, replace: boolean) => void;
}

export function DateField({ id, label, value, min, max, onCommit }: DateFieldProps) {
  const [draft, setDraft] = useState(value);
  const [synced, setSynced] = useState(value);
  const committed = useRef(false);

  if (synced !== value) {
    setSynced(value);
    setDraft(value);
  }

  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        type="date"
        value={draft}
        min={min}
        max={max}
        onChange={(e) => {
          const next = e.target.value;
          setDraft(next);
          // A half-typed date also reads as "".
          if (next === value || (next ? !validDate(next) : e.target.validity.badInput)) return;
          onCommit(next, committed.current);
          committed.current = true;
        }}
        onBlur={(e) => {
          committed.current = false;
          setDraft(value);
          // React skips the write when state is already "", leaving typed segments on screen.
          if (e.target.validity.badInput) e.target.value = value;
        }}
      />
    </div>
  );
}
