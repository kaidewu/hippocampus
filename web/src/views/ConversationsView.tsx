import { useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { conversationsQueryOptions } from "../api/conversations";
import { ConversationTable } from "../components/ConversationTable";
import { PagedRegion } from "../components/LibraryTables";
import type { CursorParams } from "../types/api";

export function ConversationsView() {
  const params: CursorParams = useSearch({ from: "/_app/conversations" });
  const navigate = useNavigate();
  const query = useQuery(conversationsQueryOptions(params));
  return (
    <main className="container page library-page">
      <h1>Conversations</h1>
      <PagedRegion
        query={query}
        label="conversations"
        count={(n) => `${n.toLocaleString("en")} ${n === 1 ? "conversation" : "conversations"}`}
        pager={{ to: "/conversations", params }}
        hasCursor={!!(params.after || params.before)}
        filtered={false}
        empty={{ plain: "No conversations yet. Migrated and captured conversations appear here.", filtered: "" }}
        onFirstPage={() => void navigate({ to: "/conversations", search: {}, replace: true })}
      >
        {(items) => <ConversationTable items={items} />}
      </PagedRegion>
    </main>
  );
}
