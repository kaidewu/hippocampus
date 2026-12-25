import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { dictionaryQueryOptions } from "../api/dictionary";
import { DictionaryEntry } from "../components/DictionaryEntry";
import { PagedRegion } from "../components/LibraryTables";
import { normalizeDictionary } from "../lib/dictionaryParams";
import { countLabel, handleKey } from "../lib/format";
import { forgottenQueryOptions } from "../queryClient";
import type { DictionaryParams } from "../types/api";

const NO_KEYS: string[] = [];

function Lookup({ q, onLookup }: { q: string | undefined; onLookup: (q: string | undefined) => void }) {
  const id = useId();
  const field = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(q ?? "");
  const [seen, setSeen] = useState(q);
  if (q !== seen) {
    setSeen(q);
    setText(q ?? "");
  }
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const next = normalizeDictionary({ q: text }).q;
    setText(next ?? "");
    if (next !== q) onLookup(next);
  };
  return (
    <form role="search" aria-label="Dictionary" onSubmit={submit} className="field">
      <label htmlFor={id}>Find a term or alias</label>
      <div className="field-row dictionary-find">
        <input ref={field} id={id} type="text" autoComplete="off" enterKeyHint="search" value={text} onChange={(e) => setText(e.target.value)} />
        <button type="submit">Find</button>
        {q && (
          <button
            type="button"
            onClick={() => {
              onLookup(undefined);
              field.current?.focus();
            }}
          >
            Show all entries
          </button>
        )}
      </div>
    </form>
  );
}

export function DictionaryView() {
  // The router merges the validated search over the raw one, so it is normalized again.
  const params = normalizeDictionary(useSearch({ from: "/_app/dictionary" }) as Record<string, unknown>);
  const { q, entry, after, before } = params;
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const query = useQuery(dictionaryQueryOptions(params));
  const forgotten = useQuery(forgottenQueryOptions).data ?? NO_KEYS;
  const heading = useRef<HTMLHeadingElement>(null);
  const focused = useRef<Element | null>(null);
  const known = useRef(forgotten.length);

  useEffect(() => {
    if (forgotten.length === known.current) return;
    known.current = forgotten.length;
    void queryClient.invalidateQueries({ queryKey: ["dictionary"] });
    if (focused.current && !focused.current.isConnected && document.activeElement === document.body) {
      focused.current = null;
      heading.current?.focus({ preventScroll: true });
    }
  }, [forgotten, queryClient]);

  const go = (search: DictionaryParams, inPlace = false) => {
    const clean = Object.fromEntries(Object.entries(search).filter(([, v]) => v !== undefined));
    void navigate({ to: "/dictionary", search: clean, replace: inPlace, resetScroll: !inPlace });
  };
  const focusHeading = () => heading.current?.focus({ preventScroll: true });

  return (
    <main
      className="container page dictionary-page"
      onFocus={(e) => {
        focused.current = e.target;
      }}
      onBlur={() => {
        focused.current = null;
      }}
    >
      <h1 tabIndex={-1} ref={heading}>Personal Dictionary</h1>
      <Lookup q={q} onLookup={(next) => go({ q: next })} />
      <PagedRegion
        query={query}
        label="entries"
        name="the dictionary"
        count={(n) => `${countLabel(n)} ${q ? (n === 1 ? "match" : "matches") : n === 1 ? "entry" : "entries"}`}
        pager={{ to: "/dictionary", params: { q }, onTurn: focusHeading }}
        hasCursor={!!(after || before)}
        filtered={!!q}
        empty={{
          plain: "No terms or aliases recorded yet. Agents add them when they learn how you say things.",
          filtered: `Nothing here matches “${q}”. Check the spelling, or use the search above for all pages.`,
        }}
        onFirstPage={() => {
          go({ q });
          focusHeading();
        }}
      >
        {(items) => (
          <ul className="dictionary-list">
            {items
              .filter((item) => !forgotten.includes(handleKey(item.handle)))
              .map((item) => {
                const key = handleKey(item.handle);
                return (
                  <DictionaryEntry
                    key={item.handle}
                    entry={item}
                    open={entry === key}
                    onToggle={() => go({ ...params, entry: entry === key ? undefined : key }, true)}
                  />
                );
              })}
          </ul>
        )}
      </PagedRegion>
    </main>
  );
}
