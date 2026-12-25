import { Link } from "@tanstack/react-router";
import { handleKey, kindLabel, langName } from "../lib/format";
import type { LibraryDoc } from "../types/api";

export function SourceList({ items, showOwner }: { items: LibraryDoc[]; showOwner?: boolean }) {
  return (
    <ul className="source-list">
      {items.map((d) => (
        <li key={d.handle}>
          <figure>
            {d.preview.trim() ? (
              <blockquote lang={d.lang === "und" ? undefined : d.lang}>{d.preview}</blockquote>
            ) : (
              <p className="muted">No excerpt available.</p>
            )}
            <figcaption>
              <Link to="/docs/$key" params={{ key: handleKey(d.handle) }}>{d.date} {kindLabel(d.kind)}</Link>
              <span>{langName(d.lang)}</span>
              <span>Saved from {d.client}</span>
              <span>{d.handle}</span>
              {d.author === "agent" ? <span>Written by an agent</span> : showOwner && <span>In my words</span>}
            </figcaption>
          </figure>
        </li>
      ))}
    </ul>
  );
}
