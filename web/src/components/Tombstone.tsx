import { Link } from "@tanstack/react-router";
import type { ReactNode } from "react";

interface Props {
  kind: "forgotten" | "missing" | "ambiguous";
  noun: "entity" | "document";
  handle?: string;
  back: ReactNode;
}

export function Tombstone({ kind, noun, handle, back }: Props) {
  if (kind === "forgotten") {
    return (
      <div className="tombstone">
        <h1>Forgotten</h1>
        <p>This {noun} was forgotten. Its content has been erased.</p>
        {handle && <p className="cell-sub">{handle}</p>}
        <p>{back}</p>
      </div>
    );
  }
  if (kind === "ambiguous") {
    return (
      <div className="empty-state">
        <p>This short handle now matches more than one {noun}.</p>
        <p>
          <Link to="/search" search={{ q: "" }}>Search</Link> or {back}
        </p>
      </div>
    );
  }
  return (
    <div className="empty-state">
      <p>This {noun} was not found.</p>
      {back}
    </div>
  );
}
