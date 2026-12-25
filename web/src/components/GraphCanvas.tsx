import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import type ForceGraph from "force-graph";
import {
  NODE_REL_SIZE,
  ZOOM_MAX,
  ZOOM_MIN,
  ZOOM_STEP,
  hitRadius,
  keyCommand,
  labelsVisible,
  nodeVal,
  panTarget,
  tip,
  type CameraCommand,
  type CanvasGraph,
  type CanvasNode,
} from "../lib/graphModel";
import { buildAdjacency, byDegree, seedMissing, type Adjacency } from "../lib/graphOverview";
import { CENTER_VAL, NEIGHBOR_VAL, applyColors, litPairs, paintCenterRing, paintHighlightRing, paintLabel, readTheme, type Theme } from "../lib/graphPaint";
import { idleLoop } from "../lib/idleLoop";
import { ErrorState } from "./ErrorState";
import { installOverview, type Overview } from "./overviewLayer";
import { Skeleton } from "./Skeleton";

type GNode = CanvasNode & { x?: number; y?: number; vx?: number; vy?: number };
type GLink = { source: string | GNode; target: string | GNode };
type Instance = ForceGraph<GNode, GLink>;
type Positions = Map<string, { x: number; y: number; degree?: number }>;
type Mode = "page" | "inline" | "expanded";

const REDUCED = "(prefers-reduced-motion: reduce)";
const FORCED = "(forced-colors: active)";
const COARSE = "(pointer: coarse)";
const ZOOM_MS = 160;
const FIT_MS = 400;
const FIT_PADDING = 24;
/** Two nodes would otherwise fill the map at the maximum zoom. */
const FOCUS_ZOOM_MAX = 3;
const BOUND_EPSILON = 1e-3;
/** Room for the labels under the framed path. */
const PATH_PADDING = 56;
const STEP_MAX_MS = 240;
const SEQUENCE_MAX_MS = 1500;
const LOCAL_HIT_MIN_PX = 12;
/** Further than this between press and release is a pan, not a click. */
const CLICK_SLOP_PX = 5;
const WAKE_EVENTS = ["pointerdown", "wheel", "touchstart"] as const;

/** Held: the settled layout stays put. A decay of 1 zeroes every alpha-scaled force on the single tick. */
function applyMotion(g: Instance, reduced: boolean, coarse: boolean, held: boolean, focused: boolean) {
  g.d3AlphaDecay(held ? 1 : reduced ? 0.05 : 0.0228)
    .cooldownTicks(reduced ? 0 : held ? 1 : 300)
    .cooldownTime(4500)
    // A dragged node captures the touch, so two fingers on nodes could not pinch.
    .enableNodeDrag(!reduced && !coarse && !focused);
}
type Idle = ReturnType<typeof idleLoop>;

const placed = ({ x, y }: GNode) => Number.isFinite(x) && Number.isFinite(y);

function savePositions(known: Map<string, GNode>, store?: Positions) {
  if (!store) return;
  for (const [handle, { x, y, degree }] of known) {
    if (typeof x === "number" && typeof y === "number" && Number.isFinite(x) && Number.isFinite(y)) store.set(handle, { x, y, degree });
  }
}

interface Props {
  graph: CanvasGraph;
  onOpen: (handle: string) => void;
  label: string;
  help: string;
  center?: string;
  highlight?: string;
  /** Global graph: the root handle while `graph` is its neighborhood. */
  focus?: string;
  /** Global graph: each new object centers the camera on that node and focuses the map. */
  reveal?: { handle: string } | null;
  /** Global graph: a line was clicked; page handles of its two ends. */
  onInspect?: (source: string, target: string) => void;
  /** Global graph: page handles of the path to light, from its start. */
  route?: string[];
  /** New on every choice of ends: only then do the lines light in sequence and the camera frame the path. */
  routeFor?: object;
  mode?: Mode;
  positions?: Positions;
  tools?: ReactNode;
}

export function GraphCanvas({ graph, onOpen, label, help, center, highlight, focus, reveal, route, routeFor, mode = "page", positions, tools, onInspect }: Props) {
  const stage = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLDivElement>(null);
  const instance = useRef<Instance | null>(null);
  const idle = useRef<Idle | null>(null);
  const reduced = useRef(false);
  const coarse = useRef(false);
  const overview = useRef<Overview | null>(null);
  const ranked = useRef<GNode[]>([]);
  const revealed = useRef(reveal);
  const pendingReveal = useRef<string | undefined>(undefined);
  const recenter = useRef<string | undefined>(undefined);
  const theme = useRef<Theme | null>(null);
  const objects = useRef(new Map<string, GNode>());
  const pendingFit = useRef(true);
  const coloredFor = useRef<{ center?: string; highlight?: string; route?: string[]; lit?: number }>({});
  const played = useRef(routeFor);
  const lit = useRef(route ? route.length - 1 : 0);
  const sequence = useRef<ReturnType<typeof setInterval>>(undefined);
  const pendingFrame = useRef(false);
  const held = useRef(false);
  /** What leaving Focus puts back. */
  const before = useRef<{ camera?: { x: number; y: number; k: number }; places?: [GNode, number, number][] } | null>(null);
  /** Nodes whose position is valid inside the held layout. */
  const inPlace = useRef(new Set<string>());
  const adjacency = useMemo<Adjacency>(() => buildAdjacency(graph.links), [graph]);
  const visibleHandles = useMemo(() => new Set(graph.nodes.map((n) => n.handle)), [graph]);
  const live = useRef({ onOpen, onInspect, center, highlight, focus, route, mode, positions, adjacency, visibleHandles });
  const helpId = useId();
  const [ready, setReady] = useState(false);
  const [failed, setFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [bound, setBound] = useState<"min" | "max" | null>(null);

  useEffect(() => {
    live.current = { onOpen, onInspect, center, highlight, focus, route, mode, positions, adjacency, visibleHandles };
  });

  const emphasized = () => {
    const { center: c, highlight: h, route: path, visibleHandles: visible } = live.current;
    if (c !== undefined) return h;
    // A path outranks hover and selection dimming.
    if (path) return undefined;
    const hovered = overview.current?.hovered();
    if (hovered !== undefined && visible.has(hovered)) return hovered;
    return h !== undefined && visible.has(h) ? h : undefined;
  };

  const paintColors = (g: Instance) => {
    const next = { center: live.current.center, highlight: emphasized(), route: live.current.route, lit: lit.current };
    coloredFor.current = next;
    applyColors(g, theme.current as Theme, next.center, next.highlight, next.route && litPairs(next.route, next.lit));
  };

  const refreshEmphasis = () => {
    const done = coloredFor.current;
    const g = instance.current;
    if (!g || !theme.current) return;
    if (done.center === live.current.center && done.highlight === emphasized() && done.route === live.current.route && done.lit === lit.current) return;
    paintColors(g);
    idle.current?.wake();
  };

  /** `only`: frame just these pages. */
  const fit = (g: Instance, ms: number, only?: string[]) => {
    const host = stage.current;
    if (!host || (!only && live.current.focus === undefined)) return void g.zoomToFit(ms, FIT_PADDING);
    const box = g.getGraphBbox(only && ((n) => only.includes(n.handle)));
    if (!box) return;
    const [x0, x1, y0, y1] = [...box.x, ...box.y];
    const padding = only ? PATH_PADDING : FIT_PADDING;
    const k = Math.min(FOCUS_ZOOM_MAX, (host.clientWidth - 2 * padding) / (x1! - x0!), (host.clientHeight - 2 * padding) / (y1! - y0!));
    g.centerAt((x0! + x1!) / 2, (y0! + y1!) / 2, ms);
    g.zoom(k, ms);
  };

  const tryReveal = () => {
    const g = instance.current;
    const node = pendingReveal.current === undefined ? undefined : objects.current.get(pendingReveal.current);
    if (!g || !node || !placed(node)) return;
    pendingReveal.current = undefined;
    // A node still moving is centered again once the layout stops.
    if (idle.current?.isBusy()) recenter.current = node.handle;
    idle.current?.wake();
    g.centerAt(node.x, node.y, reduced.current ? 0 : ZOOM_MS);
  };

  /** A path framed while the layout moves is framed again once it stops. */
  const tryFrame = () => {
    const g = instance.current;
    const path = live.current.route;
    if (!g || !pendingFrame.current || !path) return;
    const all = path.every((handle) => {
      const node = objects.current.get(handle);
      return node !== undefined && placed(node);
    });
    if (!all) return;
    if (!idle.current?.isBusy()) pendingFrame.current = false;
    idle.current?.wake();
    fit(g, reduced.current ? 0 : FIT_MS, path);
  };

  const finishSequence = () => {
    clearInterval(sequence.current);
    lit.current = live.current.route ? live.current.route.length - 1 : 0;
    refreshEmphasis();
  };

  const syncMotion = (g: Instance) => {
    applyMotion(g, reduced.current, coarse.current, held.current, live.current.focus !== undefined);
    overview.current?.hold(held.current);
  };

  /** Runs before new data reaches the graph, while `ranked` still lists what is drawn. */
  const holdLayout = (g: Instance) => {
    const root = live.current.focus;
    if (root !== undefined || before.current) pendingReveal.current = recenter.current = undefined;
    if (root !== undefined) {
      if (!before.current) {
        const drawn = ranked.current;
        held.current ||= !idle.current?.isBusy() && drawn.length > 0 && drawn.every(placed);
        before.current = {
          camera: pendingFit.current ? undefined : { ...g.centerAt(), k: g.zoom() },
          places: held.current ? drawn.map((n) => [n, n.x!, n.y!]) : undefined,
        };
        inPlace.current = new Set(drawn.map((n) => n.handle));
      }
      pendingFit.current = true;
    } else if (before.current) {
      const { camera, places } = before.current;
      before.current = null;
      if (held.current) places?.forEach(([n, x, y]) => Object.assign(n, { x, y }));
      pendingFit.current = !camera;
      if (camera) {
        const ms = reduced.current ? 0 : FIT_MS;
        g.centerAt(camera.x, camera.y, ms);
        g.zoom(camera.k, ms);
      }
    } else held.current = false;
  };

  /** The reader moved the camera: nothing automatic may move it afterwards. */
  const takeCamera = () => {
    pendingFit.current = pendingFrame.current = false;
    pendingReveal.current = recenter.current = undefined;
  };

  useEffect(() => {
    const el = canvas.current;
    const host = stage.current;
    if (!el || !host) return;
    const known = objects.current;
    let cancelled = false;
    let visible = false;
    let started = false;
    let g: Instance | null = null;
    const cleanups: (() => void)[] = [];
    const listen = (query: string, handler: (e: MediaQueryListEvent) => void) => {
      const mq = window.matchMedia(query);
      mq.addEventListener("change", handler);
      cleanups.push(() => mq.removeEventListener("change", handler));
      return mq;
    };

    const build = ({ default: Ctor }: { default: new (el: HTMLElement) => Instance }) => {
      if (cancelled) return;
      const built = new Ctor(el);
      g = built;
      const loop = idleLoop(built, () => reduced.current);
      idle.current = loop;
      theme.current = readTheme();
      const t = () => theme.current as Theme;
      const isLocal = () => live.current.center !== undefined;
      const valOf = (n: GNode) => (!isLocal() ? nodeVal(n.degree ?? 0) : n.handle === live.current.center ? CENTER_VAL : NEIGHBOR_VAL);
      paintColors(built);
      built
        .minZoom(ZOOM_MIN)
        .maxZoom(ZOOM_MAX)
        .nodeId("handle")
        .nodeRelSize(NODE_REL_SIZE)
        .nodeVal(valOf)
        .nodeLabel((n) => {
          if (isLocal()) return "";
          const box = tip({ name: n.name, node_type: n.node_type, degree: n.degree ?? 0 });
          box.className = "graph-tip glass";
          return box;
        })
        .nodeCanvasObjectMode(() => "after")
        .nodeCanvasObject((n, ctx, k) => {
          const { center: c, highlight: h, visibleHandles: visible } = live.current;
          const isCenter = n.handle === c;
          const isHighlight = !isCenter && n.handle === h;
          if (isCenter) paintCenterRing(ctx, n, t(), k);
          if (isHighlight) paintHighlightRing(ctx, n, t(), k);
          if (isCenter || isHighlight || labelsVisible(visible.size, k)) paintLabel(ctx, n, t(), k, isCenter);
        })
        .nodePointerAreaPaint((n, color, ctx, k) => {
          ctx.fillStyle = color;
          ctx.beginPath();
          ctx.arc(n.x ?? 0, n.y ?? 0, hitRadius(Math.sqrt(valOf(n)) * NODE_REL_SIZE, k, LOCAL_HIT_MIN_PX), 0, 2 * Math.PI);
          ctx.fill();
        })
        .onNodeClick((n) => live.current.onOpen(n.handle))
        .onNodeDrag(() => {
          loop.setBusy(true);
          overview.current?.drag(true);
        })
        .onNodeDragEnd(() => overview.current?.drag(false))
        .onZoomEnd(({ k }) => setBound(k <= ZOOM_MIN + BOUND_EPSILON ? "min" : k >= ZOOM_MAX - BOUND_EPSILON ? "max" : null))
        .enablePanInteraction((e: MouseEvent | TouchEvent) => live.current.mode !== "inline" || !("touches" in e) || e.touches.length > 1);

      const size = () => built.width(host.clientWidth).height(host.clientHeight);
      const tryFit = () => {
        if (!pendingFit.current || loop.isBusy() || objects.current.size === 0 || !host.clientWidth || !host.clientHeight) return;
        pendingFit.current = false;
        loop.wake();
        fit(built, reduced.current ? 0 : FIT_MS);
      };
      built.onEngineStop(() => {
        overview.current?.relax();
        loop.setBusy(false);
        savePositions(objects.current, live.current.positions);
        if (held.current && live.current.focus === undefined) {
          held.current = false;
          syncMotion(built);
        }
        tryFit();
        tryReveal();
        tryFrame();
        const again = objects.current.get(recenter.current ?? "");
        recenter.current = undefined;
        if (again && live.current.visibleHandles.has(again.handle)) built.centerAt(again.x, again.y, reduced.current ? 0 : ZOOM_MS);
      });
      size();
      const resize = new ResizeObserver(() => {
        size();
        if (!host.clientWidth || !host.clientHeight) return;
        loop.wake();
        tryFit();
      });
      resize.observe(host);
      cleanups.push(() => resize.disconnect());

      reduced.current = listen(REDUCED, (e) => {
        reduced.current = e.matches;
        syncMotion(built);
        if (e.matches) finishSequence();
      }).matches;
      coarse.current = listen(COARSE, (e) => {
        coarse.current = e.matches;
        syncMotion(built);
      }).matches;
      syncMotion(built);
      const recolor = () => {
        theme.current = readTheme();
        overview.current?.forgetWidths();
        paintColors(built);
        loop.wake();
      };
      if (!isLocal()) {
        // Never onBackgroundClick: with it, a press that moves at all counts as a drag and pages lose clicks.
        // force-graph also passes the press event, which its types leave out.
        const lineClick = ({ source, target }: GLink, up: MouseEvent, down: MouseEvent) => {
          if (Math.hypot(up.clientX - down.clientX, up.clientY - down.clientY) > CLICK_SLOP_PX) return;
          const handle = (end: string | GNode) => (typeof end === "string" ? end : end.handle);
          live.current.onInspect?.(handle(source), handle(target));
        };
        built.onLinkClick(lineClick as (link: GLink, up: MouseEvent) => void);
        const layer = installOverview(
          built,
          host,
          el,
          {
            theme: t,
            adjacency: () => live.current.adjacency,
            ranked: () => ranked.current,
            emphasized,
            root: () => live.current.focus,
            route: () => live.current.route,
            selected: () => live.current.highlight,
            moving: loop.isBusy,
            coarse: () => coarse.current,
          },
          refreshEmphasis,
        );
        overview.current = layer;
        cleanups.push(() => {
          layer.dispose();
          overview.current = null;
        });
        // Keeps the layout framed as it unfolds, until the reader takes the camera.
        built.onEngineTick(() => {
          if (pendingFit.current && !held.current && host.clientWidth && host.clientHeight) fit(built, 0);
          tryReveal();
        });
        void document.fonts?.ready.then(() => {
          if (!cancelled) recolor();
        });
      }
      listen(FORCED, recolor);
      const watch = new MutationObserver(recolor);
      watch.observe(document.documentElement, { attributes: true, attributeFilter: ["data-palette", "data-scheme"] });
      cleanups.push(() => watch.disconnect());

      const enter = () => loop.setInside(true);
      const leave = () => loop.setInside(false);
      const wake = () => {
        takeCamera();
        loop.wake();
      };
      const documentChanged = () => loop.documentChanged();
      document.addEventListener("visibilitychange", documentChanged);
      host.addEventListener("pointerenter", enter, { passive: true });
      host.addEventListener("pointerleave", leave, { passive: true });
      // Capture: the zoom behaviour stops wheel and touchstart from bubbling out of the canvas.
      WAKE_EVENTS.forEach((name) => host.addEventListener(name, wake, { capture: true, passive: true }));
      cleanups.push(() => {
        host.removeEventListener("pointerenter", enter);
        host.removeEventListener("pointerleave", leave);
        WAKE_EVENTS.forEach((name) => host.removeEventListener(name, wake, { capture: true }));
        document.removeEventListener("visibilitychange", documentChanged);
      });

      el.querySelector("canvas")?.setAttribute("aria-hidden", "true");
      instance.current = built;
      loop.setOnScreen(visible);
      setReady(true);
    };

    const io = new IntersectionObserver(
      (entries) => {
        visible = entries.at(-1)?.isIntersecting ?? visible;
        if (!started) {
          if (!visible) return;
          started = true;
          import("force-graph")
            .then((m) => build(m as unknown as { default: new (el: HTMLElement) => Instance }))
            .catch(() => {
              if (!cancelled) setFailed(true);
            });
        } else idle.current?.setOnScreen(visible);
      },
      { rootMargin: "200px" },
    );
    io.observe(host);

    return () => {
      cancelled = true;
      io.disconnect();
      cleanups.forEach((c) => c());
      savePositions(known, live.current.positions);
      idle.current?.stop();
      idle.current = null;
      g?._destructor();
      instance.current = null;
      setReady(false);
    };
    // The helpers read only refs, so the instance is rebuilt on retry alone.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [attempt]);

  useEffect(() => {
    if (!ready || !instance.current) return;
    holdLayout(instance.current);
    const known = objects.current;
    const store = live.current.positions;
    const nodes = graph.nodes.map((n) => {
      const kept = known.get(n.handle) ?? { ...n, ...store?.get(n.handle) };
      known.set(n.handle, kept);
      return Object.assign(kept, n);
    });
    const links: GLink[] = graph.links.map((l) => ({ source: l.source, target: l.target }));
    const local = live.current.center !== undefined;
    // Warmup blocks the page, so reduced motion pays it once: later nodes are seeded and nothing placed moves.
    const warmup = !held.current && reduced.current && (local || !nodes.some(placed));
    if (warmup && !local) {
      // This layout starts from scratch and would land on the positions of filtered-out nodes.
      store?.clear();
      for (const handle of known.keys()) if (!live.current.visibleHandles.has(handle)) known.delete(handle);
    }
    if (held.current) {
      for (const n of nodes) {
        // A position from an earlier layout could lie under a circle that stayed.
        if (live.current.focus !== undefined && !inPlace.current.has(n.handle)) n.x = n.y = undefined;
        inPlace.current.add(n.handle);
        n.vx = n.vy = 0;
      }
    }
    if (held.current || (reduced.current && !warmup)) seedMissing(nodes, graph.links, [...known.values(), ...(store?.values() ?? [])]);
    ranked.current = byDegree(nodes);
    overview.current?.keep(live.current.visibleHandles);
    syncMotion(instance.current);
    instance.current.warmupTicks(warmup ? 135 : 0);
    idle.current?.setBusy(true);
    instance.current.graphData({ nodes, links });
  }, [graph, ready]);

  useEffect(() => {
    pendingFit.current = true;
  }, [center, mode]);

  // Declared before the repaint below, so a new path never paints with the old line count.
  useEffect(() => {
    if (!ready) return;
    const fresh = played.current !== routeFor;
    played.current = routeFor;
    const lines = route ? route.length - 1 : 0;
    const play = fresh && lines > 0 && !reduced.current;
    lit.current = play ? 0 : lines;
    // A filter or Focus change shows the new path at once and leaves the camera.
    if (!fresh) pendingFrame.current = false;
    else if (route) {
      takeCamera();
      pendingFrame.current = true;
      tryFrame();
    }
    if (!play) return;
    sequence.current = setInterval(
      () => {
        lit.current += 1;
        if (lit.current >= lines) clearInterval(sequence.current);
        refreshEmphasis();
      },
      Math.min(STEP_MAX_MS, SEQUENCE_MAX_MS / lines),
    );
    return () => clearInterval(sequence.current);
    // The helpers read only refs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [route, routeFor, ready]);

  useEffect(() => {
    if (ready) refreshEmphasis();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [center, highlight, focus, route, graph, ready]);

  useEffect(() => {
    if (!ready || !reveal || revealed.current === reveal) return;
    revealed.current = reveal;
    takeCamera();
    canvas.current?.focus();
    pendingReveal.current = reveal.handle;
    tryReveal();
  }, [reveal, ready]);

  const retry = () => {
    setFailed(false);
    setAttempt((a) => a + 1);
  };

  const atMin = bound === "min";
  const atMax = bound === "max";

  const run = (cmd: CameraCommand) => {
    const g = instance.current;
    if (!g) return;
    takeCamera();
    idle.current?.wake();
    const ms = reduced.current ? 0 : ZOOM_MS;
    if (cmd === "fit") fit(g, reduced.current ? 0 : FIT_MS);
    else if ("zoom" in cmd) g.zoom(g.zoom() * cmd.zoom, ms);
    else {
      const to = panTarget(g.centerAt(), g.zoom(), ...cmd.pan);
      g.centerAt(to.x, to.y, ms);
    }
  };
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const cmd = keyCommand(e);
    if (!cmd) return;
    e.preventDefault();
    run(cmd);
  };

  return (
    <>
      <div className="graph-stage" ref={stage}>
        <div
          ref={canvas}
          className="graph-canvas"
          role="group"
          tabIndex={ready ? 0 : -1}
          aria-roledescription="interactive map"
          aria-label={label}
          aria-describedby={ready ? helpId : undefined}
          onKeyDown={onKeyDown}
        />
        {!ready && !failed && <Skeleton label="Loading graph view" />}
        {failed && <ErrorState message="Could not load the graph view." onRetry={retry} />}
        <div className="graph-tools">
          <button type="button" aria-label="Zoom out" disabled={!ready} aria-disabled={atMin} onClick={() => !atMin && run({ zoom: 1 / ZOOM_STEP })}>
            −
          </button>
          <button type="button" aria-label="Zoom in" disabled={!ready} aria-disabled={atMax} onClick={() => !atMax && run({ zoom: ZOOM_STEP })}>
            +
          </button>
          <button type="button" aria-label="Fit to view" disabled={!ready} onClick={() => run("fit")}>
            Fit
          </button>
          {tools}
        </div>
      </div>
      <p id={helpId} className="graph-help">
        {help}
      </p>
    </>
  );
}
