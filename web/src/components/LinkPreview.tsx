import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useContext, useEffect, useLayoutEffect, useRef } from "react";
import { ApiError } from "../api/client";
import { nodeQueryOptions } from "../api/nodes";
import { handleKey, oneLine } from "../lib/format";
import { ReferenceContext, type Interest } from "./ReferenceLink";
import { TypeBadge } from "./TypeBadge";

const MARGIN = 16;
const GAP = 8;
const UNAVAILABLE = new Set([400, 404, 409]);

/** Start edge on the link, inside the viewport margin; below it, or above when it does not fit. */
function place(card: HTMLElement, anchor: DOMRect) {
  const width = document.documentElement.clientWidth || window.innerWidth;
  const height = document.documentElement.clientHeight || window.innerHeight;
  const below = anchor.bottom + GAP;
  const fits = below + card.offsetHeight <= height - MARGIN;
  card.style.left = `${Math.max(MARGIN, Math.min(anchor.left, width - MARGIN - card.offsetWidth))}px`;
  card.style.top = `${fits ? below : Math.max(MARGIN, anchor.top - GAP - card.offsetHeight)}px`;
}

const offScreen = (r: DOMRect) =>
  r.bottom < 0 || r.right < 0 || r.top > window.innerHeight || r.left > window.innerWidth;

export function LinkPreview({ interest }: { interest: Interest }) {
  const { article, previewId, show, hide } = useContext(ReferenceContext);
  const queryClient = useQueryClient();
  const query = useQuery({ ...nodeQueryOptions(handleKey(interest.handle)), retry: false });
  const card = useRef<HTMLDivElement>(null);
  const status = query.error instanceof ApiError ? query.error.status : 0;
  // A failed refetch keeps the old data, which must not show beside the error.
  const data = query.isError ? undefined : query.data;
  const redirected = Boolean(data?.redirected_from);

  useEffect(() => {
    if (!redirected || !article) return;
    void queryClient.invalidateQueries({ queryKey: nodeQueryOptions(article).queryKey, exact: true });
  }, [redirected, article, interest.handle, queryClient]);

  useLayoutEffect(() => {
    card.current?.showPopover?.();
  }, []);

  useLayoutEffect(() => {
    const update = () => {
      if (!card.current) return;
      const anchor = interest.anchor.getBoundingClientRect();
      if (!interest.anchor.isConnected || offScreen(anchor)) hide(interest.id);
      else place(card.current, anchor);
    };
    update();
    window.addEventListener("scroll", update, true);
    window.addEventListener("resize", update);
    return () => {
      window.removeEventListener("scroll", update, true);
      window.removeEventListener("resize", update);
    };
  });

  if (status === 410) return null;

  let summary = "Loading summary…";
  if (query.isError) summary = "Preview unavailable. The link still works.";
  else if (data) summary = data.summary?.trim() ? oneLine(data.summary, 280) : "No summary yet.";

  return (
    <div
      ref={card}
      id={previewId}
      className="link-preview"
      role="tooltip"
      popover="manual"
      onPointerEnter={(e) => {
        if (e.pointerType === "mouse") show(interest);
      }}
      onPointerLeave={(e) => {
        if (e.pointerType === "mouse") hide(interest.id, true);
      }}
    >
      {UNAVAILABLE.has(status) ? (
        <p className="link-preview-summary">This page is not available.</p>
      ) : (
        <>
          <p className="link-preview-name">{data?.name ?? interest.name}</p>
          <p className="link-preview-type">
            <TypeBadge type={data?.node_type ?? interest.type} />
          </p>
          <p className="link-preview-summary">{summary}</p>
        </>
      )}
    </div>
  );
}
