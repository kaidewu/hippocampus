import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import { useEffect, type ReactNode } from "react";
import { ApiError } from "../api/client";
import { nodeDocumentsInfiniteOptions, nodeHistoryInfiniteOptions, nodeQueryOptions } from "../api/nodes";
import { DocTable } from "../components/LibraryTables";
import { HistoryList } from "../components/HistoryList";
import { LinkTables } from "../components/LinkTables";
import { ErrorState } from "../components/ErrorState";
import { MoreRegion } from "../components/MoreRegion";
import { Skeleton } from "../components/Skeleton";
import { Tombstone } from "../components/Tombstone";
import { TypeBadge } from "../components/TypeBadge";
import { handleKey } from "../lib/format";
import type { HistoryPage, LibraryDoc, ListPage, NodeDetail } from "../types/api";

const back = <Link to="/library" search={{}}>Library</Link>;

function Sections({ node, nodeKey }: { node: NodeDetail; nodeKey: string }) {
  const docs = useInfiniteQuery(nodeDocumentsInfiniteOptions(nodeKey));
  const history = useInfiniteQuery(nodeHistoryInfiniteOptions(nodeKey));
  return (
    <>
      <section aria-labelledby="links-h">
        <h2 id="links-h">Links</h2>
        <LinkTables name={node.name} links={node.links} />
      </section>
      <section aria-labelledby="docs-h">
        <h2 id="docs-h">Documents</h2>
        <MoreRegion<ListPage<LibraryDoc>, LibraryDoc>
          query={docs}
          label="linked documents"
          emptyMessage="No documents mention this entity yet."
          moreLabel="Show more documents"
          moreError="Could not load more documents."
          head={(p) => <p role="status" className="muted">{p.total} linked {p.total === 1 ? "document" : "documents"}</p>}
        >
          {(items) => <DocTable items={items} />}
        </MoreRegion>
      </section>
      <section aria-labelledby="history-h">
        <h2 id="history-h">History</h2>
        <MoreRegion<HistoryPage, HistoryPage["items"][number]>
          query={history}
          label="history"
          emptyMessage="No changes recorded."
          moreLabel="Show older changes"
          moreError="Could not load more changes."
        >
          {(items) => <HistoryList entries={items} />}
        </MoreRegion>
      </section>
    </>
  );
}

function Header({ node }: { node: NodeDetail }) {
  return (
    <>
      <p>{back}</p>
      <header className="node-head">
        <h1>{node.name}</h1>
        <TypeBadge type={node.node_type} />
        <p className="cell-sub">{node.handle}</p>
      </header>
      {node.redirected_from && <p role="status" className="notice">{node.redirected_from} was merged into this entity.</p>}
      {node.summary ? <p className="reader-short">{node.summary}</p> : <p className="muted">No summary yet.</p>}
      {node.aliases.length > 0 ? (
        <div className="alias-line">
          <span>Also known as</span>
          <ul className="alias-list">
            {node.aliases.map((a) => <li key={a}>{a}</li>)}
          </ul>
        </div>
      ) : (
        <p className="muted">No aliases.</p>
      )}
    </>
  );
}

export function NodeView() {
  const { key } = useParams({ from: "/_app/nodes/$key" });
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const query = useQuery(nodeQueryOptions(key));
  const data = query.data;

  useEffect(() => {
    if (!data?.redirected_from) return;
    const canonical = handleKey(data.handle);
    if (canonical === key) return;
    queryClient.setQueryData(nodeQueryOptions(canonical).queryKey, data);
    void navigate({ to: "/nodes/$key", params: { key: canonical }, replace: true });
  }, [data, key, navigate, queryClient]);

  let body: ReactNode;
  if (query.isPending) {
    body = <Skeleton label="Loading entity" />;
  } else if (query.isError) {
    const status = query.error instanceof ApiError ? query.error.status : 0;
    if (status === 410) body = <Tombstone kind="forgotten" noun="entity" handle={`n:${key}`} back={back} />;
    else if (status === 404 || status === 400) body = <Tombstone kind="missing" noun="entity" back={back} />;
    else if (status === 409) body = <Tombstone kind="ambiguous" noun="entity" back={back} />;
    else body = <ErrorState message="Could not load this entity." onRetry={() => void query.refetch()} />;
  } else {
    body = (
      <>
        <Header node={query.data} />
        {(!query.data.redirected_from || handleKey(query.data.handle) === key) && (
          <Sections node={query.data} nodeKey={handleKey(query.data.handle)} />
        )}
      </>
    );
  }

  return <main className="container page node-page">{body}</main>;
}
