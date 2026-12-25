import { Link } from "@tanstack/react-router";
import type { CursorParams, DictionaryParams, LibraryParams, TimelineParams } from "../types/api";

interface PagerProps {
  to: "/library" | "/conversations" | "/dictionary" | "/timeline";
  params: LibraryParams | CursorParams | DictionaryParams | TimelineParams;
  next: string | null;
  prev: string | null;
  onTurn?: () => void;
}

export function Pager({ to, params, next, prev, onTurn }: PagerProps) {
  if (!next && !prev) return null;
  const base: Record<string, string | undefined> = { ...params };
  delete base.after;
  delete base.before;
  const link = (label: string, cursor: Record<string, string>) => (
    <Link
      to={to}
      search={{ ...base, ...cursor } as never}
      className="button"
      onClick={(e) => {
        if (!e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) onTurn?.();
      }}
    >
      {label}
    </Link>
  );
  const off = (label: string) => <span className="pager-off" aria-disabled="true">{label}</span>;
  return (
    <nav className="pager" aria-label="Pagination">
      {prev ? link("Previous", { before: prev }) : off("Previous")}
      {next ? link("Next", { after: next }) : off("Next")}
    </nav>
  );
}
