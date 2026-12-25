import { Link } from "@tanstack/react-router";
import { useEffect, useRef } from "react";
import { handleKey } from "../lib/format";
import type { SearchNode } from "../types/api";
import { DictionaryDetails } from "./DictionaryDetails";
import { TypeBadge } from "./TypeBadge";

interface DictionaryEntryProps {
  entry: SearchNode;
  open: boolean;
  onToggle: () => void;
}

export function DictionaryEntry({ entry, open, onToggle }: DictionaryEntryProps) {
  const button = useRef<HTMLButtonElement>(null);
  const clicked = useRef(false);
  // Only after a click: a restored page keeps the scroll position the browser gives it.
  useEffect(() => {
    if (open && clicked.current) button.current?.scrollIntoView?.({ block: "nearest" });
    clicked.current = false;
  }, [open]);

  return (
    <li>
      <div className="dictionary-title">
        <h2><Link to="/nodes/$key" params={{ key: handleKey(entry.handle) }}>{entry.name}</Link></h2>
        <TypeBadge type={entry.node_type} />
        <span className="dictionary-handle">{entry.handle}</span>
      </div>
      {entry.aliases.length > 0 && (
        <div className="alias-line">
          <span>Also known as</span>
          <ul className="alias-list">
            {entry.aliases.map((a) => <li key={a}>{a}</li>)}
          </ul>
        </div>
      )}
      {entry.summary?.trim()
        ? <p className="dictionary-meaning">{entry.summary}</p>
        : <p className="muted">No meaning recorded.</p>}
      <button
        type="button"
        ref={button}
        aria-expanded={open}
        onClick={() => {
          clicked.current = true;
          onToggle();
        }}
      >
        Related pages and examples{" "}
        <span className="visually-hidden">for {entry.name}</span>
      </button>
      {open && <DictionaryDetails handle={entry.handle} />}
    </li>
  );
}
