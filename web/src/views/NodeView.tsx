import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useLocation, useNavigate, useParams } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { ApiError } from "../api/client";
import { nodeDocumentsInfiniteOptions, nodeHistoryInfiniteOptions, nodeQueryOptions } from "../api/nodes";
import { SourceList } from "../components/SourceList";
import { HistoryList } from "../components/HistoryList";
import { RelationList } from "../components/RelationList";
import { LocalMap } from "../components/LocalMap";
import { LinkPreview } from "../components/LinkPreview";
import { MemoryTrail } from "../components/MemoryTrail";
import { SourceInspector } from "../components/SourceInspector";
import { ReferenceContext, ReferenceLink, useReferences } from "../components/ReferenceLink";
import { ErrorState } from "../components/ErrorState";
import { MoreRegion } from "../components/MoreRegion";
import { Skeleton } from "../components/Skeleton";
import { Tombstone } from "../components/Tombstone";
import { linkSummary } from "../lib/articleLinks";
import { handleKey } from "../lib/format";
import { typeLabel } from "../lib/nodeTypes";
import { readTrail, resolveTrail, trailEpoch, type TrailStep } from "../lib/trail";
import { forgottenQueryOptions } from "../queryClient";
import type { Author, HistoryPage, LibraryDoc, ListPage, NodeDetail, Relationship } from "../types/api";

const back = <Link to="/library" search={{}}>Index</Link>;

const SOURCES: Record<Author, { title: string; label: string; wrote: [string, string]; empty: string; more: string }> = {
  user: {
    title: "In my words",
    label: "documents you wrote",
    wrote: ["document you wrote", "documents you wrote"],
    empty: "No document you wrote is linked to this page yet.",
    more: "Show more in my words",
  },
  agent: {
    title: "From agents",
    label: "documents written by agents",
    wrote: ["document written by an agent", "documents written by agents"],
    empty: "No document written by an agent is linked to this page yet.",
    more: "Show more from agents",
  },
};

function Sources({ nodeKey, author }: { nodeKey: string; author: Author }) {
  const query = useInfiniteQuery(nodeDocumentsInfiniteOptions(nodeKey, author));
  const { title, label, wrote, empty, more } = SOURCES[author];
  return (
    <section className={`sources sources-${author}`} aria-labelledby={`sources-${author}-h`}>
      <h2 id={`sources-${author}-h`}>{title}</h2>
      <MoreRegion<ListPage<LibraryDoc>, LibraryDoc>
        query={query}
        label={label}
        emptyMessage={empty}
        moreLabel={more}
        moreError={`Could not load more ${label}.`}
        head={(p) => <p role="status" className="muted">{p.total} {wrote[p.total === 1 ? 0 : 1]}</p>}
      >
        {(items) => <SourceList items={items} />}
      </MoreRegion>
    </section>
  );
}

interface SectionsProps {
  node: NodeDetail;
  nodeKey: string;
  onInspect: (r: Relationship) => void;
}

function Sections({ node, nodeKey, onInspect }: SectionsProps) {
  const history = useInfiniteQuery(nodeHistoryInfiniteOptions(nodeKey));
  return (
    <>
      <section aria-labelledby="links-h">
        <h2 id="links-h">Connections</h2>
        <RelationList
          name={node.name}
          links={node.links}
          inspect={{ subject: { handle: node.handle, name: node.name, node_type: node.node_type }, onInspect }}
        />
      </section>
      <Sources nodeKey={nodeKey} author="user" />
      <Sources nodeKey={nodeKey} author="agent" />
      <p className="article-timeline">
        <Link to="/timeline" search={{ node: nodeKey }}>View timeline</Link>
      </p>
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

function Summary({ node }: { node: NodeDetail }) {
  const segments = useMemo(
    () => linkSummary(node.summary ?? "", node.links, [node.name, ...node.aliases]),
    [node.summary, node.links, node.name, node.aliases],
  );
  if (!node.summary?.trim()) return <p className="muted">No summary yet.</p>;
  return (
    <p className="article-summary">
      {segments.map((seg) => {
        if (typeof seg === "string") return seg;
        const edge = node.links.find((l) => l.other_handle === seg.handle);
        // Keyed by handle so a removed reference never hands its DOM node, and focus, to the next one.
        return edge ? <ReferenceLink key={seg.handle} handle={seg.handle} name={seg.text} type={edge.other_type} /> : seg.text;
      })}
    </p>
  );
}

function Header({ node, titleRef }: { node: NodeDetail; titleRef: RefObject<HTMLHeadingElement | null> }) {
  return (
    <>
      <header className="article-entry">
        <h1 id="article-title" tabIndex={-1} ref={titleRef}>{node.name}</h1>
        <p className="article-kind">
          <span>{typeLabel(node.node_type)}</span>
          {node.closed_on && <> · <span className="article-state">Closed <time dateTime={node.closed_on}>{node.closed_on}</time></span></>}{" "}
          <span className="article-handle">{node.handle}</span>
        </p>
      </header>
      {node.redirected_from && <p role="status" className="notice">{node.redirected_from} was merged into this entity.</p>}
      <Summary node={node} />
      {node.aliases.length > 0 && (
        <div className="alias-line">
          <span>Also known as</span>
          <ul className="alias-list">
            {node.aliases.map((a) => <li key={a}>{a}</li>)}
          </ul>
        </div>
      )}
    </>
  );
}

const NOT_ARTICLE = "";
const NO_KEYS: string[] = [];
const CLOSE_MAP = ".local-map[data-expanded] [aria-label='Close expanded map']";

export function NodeView() {
  const { key } = useParams({ from: "/_app/nodes/$key" });
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const query = useQuery(nodeQueryOptions(key));
  const data = query.data;
  const titleRef = useRef<HTMLHeadingElement>(null);
  const shown = useRef<string | null>(null);
  const [positions] = useState(() => new Map<string, { x: number; y: number }>());
  const shownHandle = query.isSuccess ? query.data.handle : null;
  const forgottenKeys = useQuery(forgottenQueryOptions).data ?? NO_KEYS;
  const storedTrail = useLocation({ select: (l) => l.state.trail });
  const focused = useRef<Element | null>(null);
  const [inspected, setInspected] = useState<{ article: string; relationship: Relationship } | null>(null);
  // Leaving the article drops the inspector, so Forward cannot reopen it.
  if (inspected && inspected.article !== key) setInspected(null);

  const node = useMemo(() => {
    if (!data) return undefined;
    const links = data.links.filter((l) => !forgottenKeys.includes(handleKey(l.other_handle)));
    return links.length === data.links.length ? data : { ...data, links };
  }, [data, forgottenKeys]);

  const article = query.isSuccess && node ? node : null;
  const { references, preview } = useReferences(
    article && handleKey(article.handle),
    new Set(article?.links.map((l) => l.other_handle)),
  );
  const freshStep = (handle: string): TrailStep | null | undefined => {
    const stepKey = handleKey(handle);
    if (forgottenKeys.includes(stepKey)) return null;
    const cached = queryClient.getQueryData(nodeQueryOptions(stepKey).queryKey);
    return cached && { handle: cached.handle, name: cached.name };
  };
  const epoch = trailEpoch();
  const trail = article
    ? { epoch, steps: resolveTrail(readTrail(storedTrail, epoch), { handle: article.handle, name: article.name }, freshStep) }
    : undefined;

  // After passive cleanups, so an unmounted expanded map has already lifted `inert`.
  useEffect(() => {
    if (!focused.current || focused.current.isConnected || document.activeElement !== document.body) return;
    focused.current = null;
    (document.querySelector<HTMLElement>(CLOSE_MAP) ?? titleRef.current)?.focus({ preventScroll: true });
  }, [forgottenKeys]);

  useEffect(() => {
    if (shownHandle === null) {
      if (shown.current !== null) shown.current = NOT_ARTICLE;
      return;
    }
    if (shown.current !== null && shown.current !== shownHandle) titleRef.current?.focus({ preventScroll: true });
    shown.current = shownHandle;
  }, [shownHandle]);

  const forgotten = query.error instanceof ApiError && query.error.status === 410;
  useEffect(() => {
    if (forgotten) positions.delete(`n:${key}`);
  }, [forgotten, key, positions]);

  useEffect(() => {
    if (!data?.redirected_from) return;
    const canonical = handleKey(data.handle);
    if (canonical === key) return;
    queryClient.setQueryData(nodeQueryOptions(canonical).queryKey, data);
    void navigate({ to: "/nodes/$key", params: { key: canonical }, replace: true, state: true });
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
  } else if (node && trail) {
    const settled = !node.redirected_from || handleKey(node.handle) === key;
    const removed = data !== node;
    body = (
      <>
        <MemoryTrail trail={trail} />
        <article className="article" aria-labelledby="article-title">
          <Header node={node} titleRef={titleRef} />
          <p className="visually-hidden" aria-live="polite">
            {removed ? "A linked page was forgotten. Its link was removed." : ""}
          </p>
          {settled && (
            <Sections node={node} nodeKey={handleKey(node.handle)} onInspect={(relationship) => setInspected({ article: key, relationship })} />
          )}
        </article>
        {/* Unmounted, not left to render nothing, so an expanded map releases the page. */}
        {settled && node.links.some((l) => l.other_handle !== node.handle) && <LocalMap node={node} positions={positions} />}
      </>
    );
  }

  return (
    <ReferenceContext.Provider value={{ ...references, trail }}>
      <main
        className="container page article-page"
        onFocus={(e) => {
          focused.current = e.target;
        }}
        onBlur={() => {
          focused.current = null;
        }}
      >
        {body}
        {preview && <LinkPreview interest={preview} />}
      </main>
      {article && inspected?.article === key && (
        <SourceInspector relationships={[inspected.relationship]} onClose={() => setInspected(null)} fallback={() => titleRef.current} />
      )}
    </ReferenceContext.Provider>
  );
}
