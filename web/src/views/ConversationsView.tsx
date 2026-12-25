import { useRef } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { conversationsQueryOptions } from "../api/conversations";
import { ConversationTable } from "../components/ConversationTable";
import { PagedRegion } from "../components/LibraryTables";
import { normalizeCursor } from "../lib/libraryParams";

export function ConversationsView() {
  const params = normalizeCursor({ ...useSearch({ from: "/_app/conversations" }) });
  const navigate = useNavigate();
  const query = useQuery(conversationsQueryOptions(params));
  const heading = useRef<HTMLHeadingElement>(null);
  const focusHeading = () => heading.current?.focus({ preventScroll: true });
  return (
    <main className="container page library-page">
      <h1 ref={heading} tabIndex={-1}>Conversations</h1>
      <PagedRegion
        query={query}
        label="conversations"
        count={(n) => `${n.toLocaleString("en")} ${n === 1 ? "conversation" : "conversations"}`}
        pager={{ to: "/conversations", params, onTurn: focusHeading }}
        hasCursor={!!(params.after || params.before)}
        filtered={false}
        empty={{ plain: "No conversations yet. Migrated and captured conversations appear here.", filtered: "" }}
        onFirstPage={() => {
          focusHeading();
          void navigate({ to: "/conversations", search: {}, replace: true });
        }}
      >
        {(items) => <ConversationTable items={items} />}
      </PagedRegion>
    </main>
  );
}
