import { useNavigate } from "@tanstack/react-router";
import { useContext, useEffect, useMemo, useRef, useState } from "react";
import { localGraph } from "../lib/graphModel";
import { handleKey } from "../lib/format";
import type { NodeDetail } from "../types/api";
import { GraphCanvas } from "./GraphCanvas";
import { PrivacyButton } from "./PrivacyButton";
import { ReferenceContext } from "./ReferenceLink";
import { RelationList } from "./RelationList";

interface Props {
  node: NodeDetail;
  positions: Map<string, { x: number; y: number }>;
}

const HELP_INLINE =
  "Drag to pan, scroll or pinch to zoom, or use two fingers on a touch screen. Arrow keys pan, + and − zoom, 0 fits. Select a page to open it.";
const HELP_EXPANDED =
  "Drag to pan, scroll or pinch to zoom. Arrow keys pan, + and − zoom, 0 fits, Escape closes. Select a page to open it.";

function inertOutside(el: HTMLElement) {
  const marked: Element[] = [];
  for (let cur: Element | null = el; cur && cur !== document.body; cur = cur.parentElement) {
    for (const sibling of cur.parentElement?.children ?? []) {
      if (sibling === cur || sibling.hasAttribute("inert")) continue;
      sibling.setAttribute("inert", "");
      marked.push(sibling);
    }
  }
  return () => marked.forEach((m) => m.removeAttribute("inert"));
}

export function LocalMap({ node, positions }: Props) {
  const navigate = useNavigate();
  const { active, trail } = useContext(ReferenceContext);
  const graph = useMemo(() => localGraph(node), [node]);
  const [expandedFor, setExpandedFor] = useState<string | null>(null);
  const expanded = expandedFor === node.handle;
  const aside = useRef<HTMLElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!expanded || !aside.current) return;
    const restore = inertOutside(aside.current);
    toggle.current?.focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      setExpandedFor(null);
      toggle.current?.focus({ preventScroll: true });
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      restore();
    };
  }, [expanded]);

  if (graph.links.length === 0) return null;

  const count = graph.links.length;
  const open = (handle: string) => {
    if (handle === node.handle) return;
    void navigate({ to: "/nodes/$key", params: { key: handleKey(handle) }, state: trail ? { trail } : undefined });
  };
  const action = expanded ? "Close expanded map" : "Expand map";
  const button = (
    <button
      ref={toggle}
      type="button"
      aria-label={action}
      title={action}
      onClick={() => setExpandedFor(expanded ? null : node.handle)}
    >
      <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" strokeWidth="1.5">
        {expanded ? <path d="M3 3l10 10M13 3L3 13" /> : <path d="M9.5 2.5h4v4M13.5 2.5l-4.5 4.5M6.5 13.5h-4v-4M2.5 13.5L7 9" />}
      </svg>
    </button>
  );

  return (
    <aside
      ref={aside}
      className="local-map"
      aria-labelledby="map-h"
      {...(expanded ? { "data-expanded": "", role: "dialog", "aria-modal": true } : {})}
    >
      <h2 id="map-h">Nearby pages</h2>
      <GraphCanvas
        graph={graph}
        onOpen={open}
        positions={positions}
        center={node.handle}
        highlight={active ?? undefined}
        mode={expanded ? "expanded" : "inline"}
        tools={
          <>
            {expanded && <PrivacyButton />}
            {button}
          </>
        }
        label={`Map of ${node.name} and ${count} connected ${count === 1 ? "page" : "pages"}.`}
        help={expanded ? HELP_EXPANDED : HELP_INLINE}
      />
      {expanded && (
        <section className="local-map-list" aria-labelledby="map-list-h">
          <h3 id="map-list-h">Connections</h3>
          <RelationList name={node.name} links={node.links} />
        </section>
      )}
    </aside>
  );
}
