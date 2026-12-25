import { useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { findByName } from "../lib/graphFocus";
import type { GraphNode } from "../types/api";
import { TypeBadge } from "./TypeBadge";

const SHOWN = 8;
const NONE = "No match in this view. Filters, focus or the snapshot limit may hide it.";

interface Props {
  nodes: GraphNode[];
  onPick: (handle: string) => void;
  label?: string;
}

export function GraphFind({ nodes, onPick, label = "Find on this map" }: Props) {
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const first = useRef<HTMLButtonElement>(null);
  const id = useId();
  const matches = useMemo(() => findByName(nodes, text), [nodes, text]);
  const shown = open && text.trim() !== "";
  const count = Math.min(SHOWN, matches.length);

  const pick = (handle: string) => {
    setText("");
    setOpen(false);
    onPick(handle);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Escape" && shown) {
      e.preventDefault();
      e.stopPropagation();
      input.current?.focus();
      setOpen(false);
    } else if (e.key === "Enter" && e.target === input.current) {
      e.preventDefault();
      setOpen(true);
      first.current?.focus();
    }
  };

  return (
    <div
      className="graph-find"
      onKeyDown={onKeyDown}
      onBlur={(e) => !e.currentTarget.contains(e.relatedTarget) && setOpen(false)}
    >
      <label htmlFor={id}>{label}</label>
      <input
        ref={input}
        id={id}
        type="text"
        inputMode="search"
        autoComplete="off"
        spellCheck={false}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          setOpen(true);
        }}
        onFocus={(e) => e.target === input.current && !e.relatedTarget?.closest(".graph-find") && setOpen(true)}
      />
      {/* Safari does not focus buttons, so a press would blur the field and close the list first. */}
      <div className={shown ? "graph-find-pop open" : "graph-find-pop"} onMouseDown={(e) => e.preventDefault()}>
        <p role="status">{shown && (matches.length ? `${count} of ${matches.length} ${matches.length === 1 ? "match" : "matches"}` : NONE)}</p>
        {shown && count > 0 && (
          <ul>
            {matches.slice(0, SHOWN).map((n, i) => (
              <li key={n.handle}>
                <button ref={i === 0 ? first : undefined} type="button" className="ghost" onClick={() => pick(n.handle)}>
                  <span className="graph-find-name">{n.name}</span>
                  <TypeBadge type={n.node_type} />
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}
