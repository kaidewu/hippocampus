import { useQuery } from "@tanstack/react-query";
import { Link, getRouteApi, useParams } from "@tanstack/react-router";
import { ApiError } from "../api/client";
import { documentQueryOptions } from "../api/documents";
import { ErrorState } from "../components/ErrorState";
import { Skeleton } from "../components/Skeleton";
import { Tombstone } from "../components/Tombstone";
import { TypeBadge } from "../components/TypeBadge";
import { handleKey, kindLabel, langName, localDay } from "../lib/format";
import type { DocumentDetail } from "../types/api";

const docRoute = getRouteApi("/_app/docs/$key");
const back = <Link to="/library" search={{ view: "documents" }}>Index</Link>;

function VersionSwitch({ doc, alternate }: { doc: DocumentDetail & { original: NonNullable<DocumentDetail["original"]> }; alternate: boolean }) {
  const same = doc.original.lang === doc.lang;
  const written = `${langName(doc.lang)} · as written`;
  const other = same ? `${langName(doc.lang)} · other version` : langName(doc.original.lang);
  return (
    <nav className="section-nav" aria-label="Document versions">
      <Link to="/docs/$key" params={{ key: handleKey(doc.handle) }} search={{}} activeOptions={{ exact: true }} replace aria-current={alternate ? undefined : "page"}>{written}</Link>
      <Link to="/docs/$key" params={{ key: handleKey(doc.handle) }} search={{ view: "alternate" }} activeOptions={{ exact: true }} replace aria-current={alternate ? "page" : undefined}>{other}</Link>
    </nav>
  );
}

function Attribution({ doc, other }: { doc: DocumentDetail; other: boolean }) {
  if (other) return <p className="attribution">Another stored version, not the text as written</p>;
  if (doc.author === "user") return <p className="attribution attribution-user">In my words</p>;
  return <p className="attribution">Written by an agent</p>;
}

function Reader({ doc }: { doc: DocumentDetail }) {
  const alternate = docRoute.useSearch().view === "alternate";
  const original = doc.original;
  const other = alternate && original ? original : null;
  const showing = other ?? doc;
  const lang = showing.lang;
  return (
    <>
      {original && <VersionSwitch doc={{ ...doc, original }} alternate={alternate} />}
      <Attribution doc={doc} other={other !== null} />
      <article className="reader" lang={lang === "und" ? undefined : lang}>{showing.text}</article>
    </>
  );
}

function Document({ doc }: { doc: DocumentDetail }) {
  return (
    <>
      <header className="reader-head">
        <h1>{doc.occurred_at ? `${doc.occurred_at} · ${kindLabel(doc.kind)}` : `${kindLabel(doc.kind)} · no date recorded`}</h1>
        <p className="conversation-meta">
          <span>Saved {localDay(doc.saved_at)}</span>
          <span>Saved from {doc.client}</span>
          <span>{langName(doc.lang)}</span>
        </p>
        <p className="cell-sub">{doc.handle}</p>
      </header>
      <section aria-labelledby="entities-h">
        <h2 id="entities-h">Entities</h2>
        {doc.nodes.length === 0 ? (
          <p className="muted">No entities are linked to this document.</p>
        ) : (
          <ul className="entity-list">
            {doc.nodes.map((n) => (
              <li key={n.handle}>
                <Link to="/nodes/$key" params={{ key: handleKey(n.handle) }}>{n.name}</Link>
                <TypeBadge type={n.node_type} />
              </li>
            ))}
          </ul>
        )}
      </section>
      <Reader doc={doc} />
    </>
  );
}

export function DocumentView() {
  const { key } = useParams({ from: "/_app/docs/$key" });
  const query = useQuery(documentQueryOptions(key));
  let body;
  if (query.isPending) {
    body = <Skeleton label="Loading document" />;
  } else if (query.isError) {
    const status = query.error instanceof ApiError ? query.error.status : 0;
    if (status === 410) body = <Tombstone kind="forgotten" noun="document" handle={`d:${key}`} back={back} />;
    else if (status === 404 || status === 400) body = <Tombstone kind="missing" noun="document" back={back} />;
    else if (status === 409) body = <Tombstone kind="ambiguous" noun="document" back={back} />;
    else body = <ErrorState message="Could not load this document." onRetry={() => void query.refetch()} />;
  } else {
    body = <Document doc={query.data} />;
  }
  return <main className="container page reader-page">{body}</main>;
}
