import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useId, useRef, useState } from "react";
import { ApiError } from "../api/client";
import { GONE, relationQueryOptions } from "../api/relations";
import { edgeLabel, handleKey, kindLabel, langName, localDay } from "../lib/format";
import { typeLabel } from "../lib/nodeTypes";
import type { EntityRef, RelationDetail, Relationship } from "../types/api";
import { ErrorState } from "./ErrorState";
import { PrivacyButton } from "./PrivacyButton";
import { Skeleton } from "./Skeleton";

const sentence = (r: Relationship) => `${r.from.name} ${edgeLabel(r.edge_type)} ${r.to.name}`;

const GONE_COPY: Record<number, string> = {
  404: "This relationship is no longer stored.",
  409: "This relationship could not be identified. Close this and open it again.",
  410: "One of these pages was forgotten, and this relationship with it.",
};

function End({ label, page }: { label: string; page: EntityRef }) {
  return (
    <div>
      <dt>{label}</dt>
      <dd>
        {page.name} <span className="muted">{typeLabel(page.node_type)}</span> <span className="muted">{page.handle}</span>
      </dd>
    </div>
  );
}

function Recorded({ source, note }: { source: Extract<RelationDetail["source"], { state: "recorded" }>; note: string | null }) {
  const mine = source.author === "user";
  return (
    <section className="source-record" data-author={source.author}>
      <p className={mine ? "attribution attribution-user" : "attribution"}>{mine ? "In my words" : "Written by an agent"}</p>
      {source.excerpt.trim() ? (
        <blockquote lang={source.lang === "und" ? undefined : source.lang}>{source.excerpt}</blockquote>
      ) : (
        <p className="muted">No excerpt available.</p>
      )}
      <p className="muted">Start of the document.{source.truncated && " It continues in the original."}</p>
      <p className="source-facts">
        <span>{kindLabel(source.kind)}</span>
        <span>{langName(source.lang)}</span>
        <span>{source.occurred_at ? `Dated ${source.occurred_at}` : "No date recorded"}</span>
        <span>Saved {localDay(source.saved_at)}</span>
        <span>Saved from {source.client}</span>
        <span>{source.handle}</span>
      </p>
      <Link className="button" to="/docs/$key" params={{ key: handleKey(source.handle) }}>Open the original document</Link>
      {note && <p className="hint">This document was saved when the relationship was first recorded. The note may have changed since.</p>}
    </section>
  );
}

interface DetailsProps {
  relationship: Relationship;
  focusTitle: () => void;
  onGone: () => void;
  onBack?: () => void;
}

function Details({ relationship, focusTitle, onGone, onBack }: DetailsProps) {
  const query = useQuery(relationQueryOptions(relationship));
  const loading = query.isFetching || (!query.data && !query.isError);
  const status = !loading && query.error instanceof ApiError && GONE.has(query.error.status) ? query.error.status : null;
  const data = loading || query.isError ? undefined : query.data;
  const shown = data ?? relationship;

  // A refetch removes the source, and any control in it that had focus.
  useEffect(() => {
    if (loading && document.activeElement === document.body) focusTitle();
  }, [loading, focusTitle]);

  useEffect(() => {
    if (status !== null) onGone();
  }, [status, onGone]);

  let state = "";
  if (status !== null) state = GONE_COPY[status]!;
  else if (data?.source.state === "none") state = "No source document was recorded for this relationship.";
  else if (data?.source.state === "forgotten") state = "The source of this relationship was forgotten. Its text is no longer stored.";
  else if (data) state = "Recorded source loaded.";

  return (
    <>
      {status === null && (
        <>
          <p className="source-sentence">{sentence(shown)}.</p>
          <dl className="source-ends">
            <End label="From" page={shown.from} />
            <End label="To" page={shown.to} />
            <div>
              <dt>Type</dt>
              <dd>{edgeLabel(shown.edge_type)}</dd>
            </div>
          </dl>
        </>
      )}
      {data && (
        <>
          <p className="source-note">{data.note ?? "No note recorded."}</p>
          <p className="muted">First recorded {localDay(data.recorded_at)}</p>
        </>
      )}
      <p role="status" className={data?.source.state === "recorded" ? "visually-hidden" : "source-state"}>{state}</p>
      {loading && <Skeleton label="Loading the recorded source" />}
      {!loading && query.isError && status === null && (
        <ErrorState
          message="Could not load the recorded source."
          onRetry={() => {
            focusTitle();
            void query.refetch();
          }}
        />
      )}
      {data?.source.state === "recorded" && <Recorded source={data.source} note={data.note} />}
      {onBack && status !== 410 && <button type="button" onClick={onBack}>Choose another relationship</button>}
    </>
  );
}

interface Props {
  relationships: Relationship[];
  onClose: () => void;
  /** Takes focus when the control that opened the dialog is gone. */
  fallback: () => HTMLElement | null;
}

export function SourceInspector({ relationships, onClose, fallback }: Props) {
  const queryClient = useQueryClient();
  const titleId = useId();
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  const choices = useRef<(HTMLButtonElement | null)[]>([]);
  const last = useRef<number | null>(null);
  const gone = useRef(false);
  const [chosen, setChosen] = useState<number | null>(relationships.length === 1 ? 0 : null);
  const relationship = chosen === null ? undefined : relationships[chosen];
  const [markGone] = useState(() => () => {
    gone.current = true;
  });

  useEffect(() => {
    if (!dialog.current?.open) dialog.current?.showModal();
    title.current?.focus();
  }, []);

  useEffect(() => {
    if (chosen === null && last.current !== null) choices.current[last.current]?.focus();
  }, [chosen]);

  const focusTitle = () => title.current?.focus();

  // The browser has already returned focus to the opener, if it still exists.
  const restore = () => {
    const at = document.activeElement;
    if (!at || at === document.body || dialog.current?.contains(at)) fallback()?.focus({ preventScroll: true });
  };
  const closed = () => {
    restore();
    onClose();
    if (!gone.current) return;
    const stale = [["graph"], ["node"]].map((queryKey) => queryClient.invalidateQueries({ queryKey }));
    void Promise.all(stale).then(restore);
  };

  return (
    <dialog ref={dialog} className="confirm-dialog source-inspector" aria-labelledby={titleId} onClose={closed}>
      <header className="source-head">
        <h2 id={titleId} ref={title} tabIndex={-1}>Source of this relationship</h2>
        <PrivacyButton />
        <button type="button" onClick={() => dialog.current?.close()}>Close</button>
      </header>
      <div className="source-body">
        {relationship ? (
          <Details
            key={relationQueryOptions(relationship).queryKey.join(" ")}
            relationship={relationship}
            focusTitle={focusTitle}
            onGone={markGone}
            onBack={relationships.length > 1 ? () => setChosen(null) : undefined}
          />
        ) : (
          <>
            <p>This line holds {relationships.length} relationships. Choose one.</p>
            <ul className="source-choices">
              {relationships.map((r, i) => (
                <li key={relationQueryOptions(r).queryKey.join(" ")}>
                  <button
                    type="button"
                    ref={(el) => {
                      choices.current[i] = el;
                    }}
                    onClick={() => {
                      last.current = i;
                      setChosen(i);
                      focusTitle();
                    }}
                  >
                    {sentence(r)}
                  </button>
                </li>
              ))}
            </ul>
          </>
        )}
      </div>
    </dialog>
  );
}
