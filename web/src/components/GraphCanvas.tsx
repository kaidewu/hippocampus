import { useEffect, useRef, useState } from "react";
import type ForceGraph from "force-graph";
import type { GraphLink, GraphNode, GraphResponse } from "../types/api";
import { NODE_REL_SIZE, hitRadius, linksLabel, nodeVal, tip } from "../lib/graphModel";
import { typeFamily } from "../lib/nodeTypes";
import { ErrorState } from "./ErrorState";
import { Skeleton } from "./Skeleton";

type GNode = GraphNode & { x?: number; y?: number };
type GLink = { source: string; target: string };
type Instance = ForceGraph<GNode, GLink>;
type Graph = Pick<GraphResponse, "nodes" | "links">;
type Theme = { dark: boolean; fills: string[]; edge: string; ink: string };

const REDUCED = "(prefers-reduced-motion: reduce)";
const DARK = "(prefers-color-scheme: dark)";

function readTheme(): Theme {
  const css = getComputedStyle(document.documentElement);
  const token = (name: string) => css.getPropertyValue(name).trim();
  return {
    dark: window.matchMedia(DARK).matches,
    fills: [1, 2, 3, 4, 5, 6].map((i) => token(`--node-${i}`)),
    edge: token("--graph-edge"),
    ink: token("--color-ink-2"),
  };
}

function applyTheme(g: Instance, theme: Theme) {
  g.nodeColor((n) => theme.fills[typeFamily(n.node_type) - 1] ?? "").linkColor(() => theme.edge);
}

function applyMotion(g: Instance, reduced: boolean) {
  g.warmupTicks(reduced ? 135 : 0)
    .d3AlphaDecay(reduced ? 0.05 : 0.0228)
    .cooldownTicks(reduced ? 0 : 300)
    .cooldownTime(4500)
    .enableNodeDrag(!reduced);
}

interface Props {
  graph: Graph;
  onOpen: (handle: string) => void;
}

export function GraphCanvas({ graph, onOpen }: Props) {
  const stage = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLDivElement>(null);
  const instance = useRef<Instance | null>(null);
  const reduced = useRef(false);
  const theme = useRef<Theme | null>(null);
  const objects = useRef(new Map<string, GNode>());
  const open = useRef(onOpen);
  const [ready, setReady] = useState(false);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    open.current = onOpen;
  });

  useEffect(() => {
    const el = canvas.current;
    const host = stage.current;
    if (!el || !host) return;
    let cancelled = false;
    let g: Instance | null = null;
    const cleanups: (() => void)[] = [];
    const listen = (query: string, handler: (e: MediaQueryListEvent) => void) => {
      const mq = window.matchMedia(query);
      mq.addEventListener("change", handler);
      cleanups.push(() => mq.removeEventListener("change", handler));
      return mq;
    };

    import("force-graph")
      .then(({ default: Ctor }) => {
        if (cancelled) return;
        const built = new Ctor<GNode, GLink>(el);
        g = built;
        theme.current = readTheme();
        const t = () => theme.current as Theme;
        applyTheme(built, t());
        built
          .nodeRelSize(NODE_REL_SIZE)
          .nodeVal((n) => nodeVal(n.degree))
          .nodeLabel((n) => {
            const el = tip(n);
            el.className = "graph-tip glass";
            return el;
          })
          .linkWidth(1)
          .nodeCanvasObjectMode(() => "after")
          .nodeCanvasObject((n, ctx, scale) => {
            if (t().dark) return;
            ctx.beginPath();
            ctx.arc(n.x ?? 0, n.y ?? 0, Math.sqrt(nodeVal(n.degree)) * NODE_REL_SIZE, 0, 2 * Math.PI);
            ctx.strokeStyle = t().ink;
            ctx.lineWidth = 1 / scale;
            ctx.stroke();
          })
          .nodePointerAreaPaint((n, color, ctx, scale) => {
            ctx.fillStyle = color;
            ctx.beginPath();
            ctx.arc(n.x ?? 0, n.y ?? 0, hitRadius(nodeVal(n.degree), scale), 0, 2 * Math.PI);
            ctx.fill();
          })
          .onNodeClick((n) => open.current(n.handle));

        let fitted = false;
        built.onEngineStop(() => {
          if (fitted || objects.current.size === 0) return;
          fitted = true;
          built.zoomToFit(reduced.current ? 0 : 400, 24);
        });
        const size = () => built.width(host.clientWidth).height(host.clientHeight);
        size();
        const resize = new ResizeObserver(size);
        resize.observe(host);
        cleanups.push(() => resize.disconnect());

        reduced.current = listen(REDUCED, (e) => {
          reduced.current = e.matches;
          applyMotion(built, e.matches);
        }).matches;
        applyMotion(built, reduced.current);
        listen(DARK, () => {
          theme.current = readTheme();
          applyTheme(built, t());
        });
        instance.current = built;
        setReady(true);
      })
      .catch(() => {
        if (!cancelled) setFailed(true);
      });

    return () => {
      cancelled = true;
      cleanups.forEach((c) => c());
      g?._destructor();
      instance.current = null;
      setReady(false);
    };
  }, [attempt]);

  useEffect(() => {
    if (!ready || !instance.current) return;
    const known = objects.current;
    const nodes = graph.nodes.map((n) => {
      const kept = known.get(n.handle) ?? { ...n };
      known.set(n.handle, kept);
      return Object.assign(kept, n);
    });
    const links: GLink[] = graph.links.map((l: GraphLink) => ({ source: l.source, target: l.target }));
    instance.current.graphData({ nodes, links });
  }, [graph, ready]);

  const retry = () => {
    setFailed(false);
    setAttempt((a) => a + 1);
  };

  return (
    <div className="graph-stage" ref={stage}>
      <div
        ref={canvas}
        className="graph-canvas"
        role="img"
        aria-label={`Graph of ${graph.nodes.length} entities and ${linksLabel(graph.links.length)}. The entity list below the graph opens each one.`}
      />
      {!ready && !failed && <Skeleton label="Loading graph view" />}
      {failed && <ErrorState message="Could not load the graph view." onRetry={retry} />}
      <button type="button" className="graph-fit glass" disabled={!ready} onClick={() => instance.current?.zoomToFit(reduced.current ? 0 : 400, 24)}>
        Fit to view
      </button>
    </div>
  );
}
