import { Link, useNavigate, useRouterState } from "@tanstack/react-router";
import { useState } from "react";
import { handleKey } from "../lib/format";
import type { SearchParams } from "../types/api";
import { AppearanceToggle } from "./AppearanceToggle";
import { PrivacyButton } from "./PrivacyButton";
import { SearchField } from "./SearchField";
import { WikiNav } from "./WikiNav";
import { Wordmark } from "./Wordmark";

export function WikiHeader({ home }: { home: boolean }) {
  const navigate = useNavigate();
  const [revision, setRevision] = useState(0);
  const location = useRouterState({ select: (s) => s.location });
  const onResults = location.pathname === "/search";
  const params = location.search as unknown as SearchParams;

  const brand = (
    <Link to="/" onClick={() => setRevision((r) => r + 1)} aria-label="Hippocampus home">
      <Wordmark />
    </Link>
  );

  return (
    <header className="wiki-header">
      <div className="wiki-brand">{home ? <h1>{brand}</h1> : brand}</div>
      <SearchField
        query={onResults ? params.q : ""}
        revision={revision}
        place={location.href}
        onOpen={(handle) => void navigate({ to: "/nodes/$key", params: { key: handleKey(handle) } })}
        onSearch={(q) => void navigate({ to: "/search", search: onResults ? { ...params, q } : { q } })}
      />
      <WikiNav />
      <div className="wiki-prefs">
        <AppearanceToggle />
        <Link to="/settings" aria-label="Settings" title="Settings">
          <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
            <circle cx="12" cy="12" r="3" />
            <path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9 7 7M17 17l2.1 2.1M4.9 19.1 7 17M17 7l2.1-2.1" />
          </svg>
        </Link>
        <PrivacyButton />
      </div>
    </header>
  );
}
