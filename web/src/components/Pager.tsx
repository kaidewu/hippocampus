import { Link } from "@tanstack/react-router";
import type { CursorParams, LibraryParams } from "../types/api";

interface PagerProps {
  to: "/library" | "/conversations";
  params: LibraryParams | CursorParams;
  next: string | null;
  prev: string | null;
}

export function Pager({ to, params, next, prev }: PagerProps) {
  if (!next && !prev) return null;
  const base: Record<string, string | undefined> = { ...params };
  delete base.after;
  delete base.before;
  const link = (label: string, cursor: Record<string, string>) => (
    <Link to={to} search={{ ...base, ...cursor } as never} className="button">{label}</Link>
  );
  const off = (label: string) => <span className="pager-off" aria-disabled="true">{label}</span>;
  return (
    <nav className="pager" aria-label="Pagination">
      {prev ? link("Previous", { before: prev }) : off("Previous")}
      {next ? link("Next", { after: next }) : off("Next")}
    </nav>
  );
}
