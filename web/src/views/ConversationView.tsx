import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { ApiError } from "../api/client";
import { conversationQueryOptions } from "../api/conversations";
import { ErrorState } from "../components/ErrorState";
import { Skeleton } from "../components/Skeleton";
import { Tombstone } from "../components/Tombstone";
import { Transcript } from "../components/Transcript";
import { durationLabel, formatWhen } from "../lib/format";
import type { ConversationItem } from "../types/api";

function Meta({ item }: { item: ConversationItem }) {
  const parts = [
    item.started_at !== null && formatWhen(item.started_at),
    durationLabel(item.started_at, item.ended_at),
    item.msg_count !== null && `${item.msg_count} ${item.msg_count === 1 ? "message" : "messages"}`,
    item.client && `Saved from ${item.client}`,
    item.project && `Project ${item.project}`,
  ].filter((p): p is string => typeof p === "string" && p !== "");
  return (
    <p className="conversation-meta">
      {parts.map((p) => <span key={p}>{p}</span>)}
      <span className="session-id">Session {item.external_id}</span>
    </p>
  );
}

const back = <Link to="/conversations" search={{}}>All conversations</Link>;

export function ConversationView() {
  const { id } = useParams({ from: "/_app/conversations/$id" });
  const query = useQuery(conversationQueryOptions(id));

  let body;
  if (query.isPending) {
    body = <Skeleton label="Loading conversation" />;
  } else if (query.isError) {
    const status = query.error instanceof ApiError ? query.error.status : undefined;
    body = status === 410 || status === 404 || status === 400 ? (
      <Tombstone kind={status === 410 ? "forgotten" : "missing"} noun="conversation" back={back} />
    ) : (
      <ErrorState message="Could not load this conversation." onRetry={() => void query.refetch()} />
    );
  } else {
    const c = query.data;
    const unreadable = c.transcript.turns.length === 0 && !c.transcript.preamble;
    body = (
      <>
        <h1>{c.title}</h1>
        <Meta item={c} />
        {unreadable ? (
          <div className="empty-state"><p>This conversation has no readable text.</p></div>
        ) : (
          <Transcript transcript={c.transcript} />
        )}
      </>
    );
  }

  return (
    <main className="container page conversation-page">
      {query.isSuccess && <p>{back}</p>}
      {body}
    </main>
  );
}
