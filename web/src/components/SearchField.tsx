import { useEffect, useLayoutEffect, useRef, useState, type FormEvent, type KeyboardEvent as InputKeyEvent } from "react";
import { handleKey } from "../lib/format";
import { useSuggestions } from "../lib/useSuggestions";
import type { SuggestedPage } from "../types/api";
import { TypeBadge } from "./TypeBadge";

interface SearchFieldProps {
  query: string;
  revision: number;
  place: string;
  onSearch: (q: string) => void;
  onOpen: (handle: string) => void;
}

const hint = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘ K" : "Ctrl K";
const LABEL = "Search pages and memories";
const LIST_ID = "wiki-suggestions";
const optionId = (handle: string) => `wiki-suggestion-${handleKey(handle)}`;

export function SearchField({ query, revision, place, onSearch, onOpen }: SearchFieldProps) {
  const [text, setText] = useState(query);
  const [synced, setSynced] = useState({ query, revision, place });
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const { pages, active, ask, dismiss, move } = useSuggestions();
  const open = pages.length > 0;
  const activePage = pages[active];
  const activeId = activePage && optionId(activePage.handle);

  if (synced.query !== query || synced.revision !== revision || synced.place !== place) {
    setSynced({ query, revision, place });
    if (synced.query !== query || synced.revision !== revision) setText(query);
    dismiss();
  }

  // Not scrollIntoView: it also scrolls the page.
  useEffect(() => {
    const box = list.current;
    const row = activeId ? document.getElementById(activeId) : null;
    if (box && row) box.scrollTop = Math.min(row.offsetTop, Math.max(box.scrollTop, row.offsetTop + row.offsetHeight - box.clientHeight));
  }, [activeId]);

  // The visual viewport also shrinks for the on-screen keyboard, which dvh ignores.
  useLayoutEffect(() => {
    const box = list.current;
    if (!box) return;
    const viewport = window.visualViewport;
    const fit = () => {
      const bottom = viewport ? viewport.offsetTop + viewport.height : window.innerHeight;
      box.style.setProperty("--suggestions-room", `${Math.max(0, bottom - box.getBoundingClientRect().top - 8)}px`);
    };
    fit();
    const resized = viewport ?? window;
    resized.addEventListener("resize", fit);
    viewport?.addEventListener("scroll", fit);
    window.addEventListener("scroll", fit);
    return () => {
      resized.removeEventListener("resize", fit);
      viewport?.removeEventListener("scroll", fit);
      window.removeEventListener("scroll", fit);
    };
  }, [open]);

  useEffect(() => {
    const focusOnShortcut = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    document.addEventListener("keydown", focusOnShortcut);
    return () => document.removeEventListener("keydown", focusOnShortcut);
  }, []);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    dismiss();
    const trimmed = text.trim();
    if (trimmed) onSearch(trimmed);
  };

  const choose = (page: SuggestedPage) => {
    setText("");
    dismiss();
    input.current?.blur();
    onOpen(page.handle);
  };

  const onKeyDown = (e: InputKeyEvent) => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!open || e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
      e.preventDefault();
      move(e.key === "ArrowDown" ? 1 : -1);
    } else if (e.key === "Enter" && activePage) {
      e.preventDefault();
      choose(activePage);
    } else if (e.key === "Escape") {
      if (open) e.preventDefault();
      dismiss();
    }
  };

  return (
    <form role="search" className="wiki-search" autoComplete="off" onSubmit={submit}>
      <label htmlFor="wiki-search-q" className="visually-hidden">{LABEL}</label>
      <input
        ref={input}
        id="wiki-search-q"
        type="text"
        inputMode="search"
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={open}
        aria-controls={open ? LIST_ID : undefined}
        aria-activedescendant={activeId}
        name="q"
        maxLength={1000}
        placeholder={LABEL}
        enterKeyHint="search"
        spellCheck={false}
        autoCapitalize="none"
        autoCorrect="off"
        aria-keyshortcuts="Meta+K Control+K"
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          ask(e.target.value);
        }}
        onKeyDown={onKeyDown}
        onBlur={dismiss}
      />
      <button type="submit" aria-label="Search">
        <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
          <circle cx="11" cy="11" r="6.5" />
          <path d="m16 16 4.5 4.5" />
        </svg>
      </button>
      <kbd aria-hidden="true">{hint}</kbd>
      {open && (
        <ul
          ref={list}
          id={LIST_ID}
          className="wiki-suggestions"
          role="listbox"
          aria-label="Suggested pages"
          onMouseDown={(e) => e.preventDefault()}
        >
          {pages.map((page, index) => (
            <li
              key={page.handle}
              id={optionId(page.handle)}
              role="option"
              aria-selected={index === active}
              onClick={() => choose(page)}
            >
              <span className="wiki-suggestion-name">{page.name}</span>{" "}
              {page.alias !== null && <span className="wiki-suggestion-alias">also known as {page.alias}</span>}{" "}
              <TypeBadge type={page.node_type} />
            </li>
          ))}
        </ul>
      )}
      <p className="visually-hidden" aria-live="polite">
        {open && `${pages.length} suggested ${pages.length === 1 ? "page" : "pages"}`}
      </p>
    </form>
  );
}
