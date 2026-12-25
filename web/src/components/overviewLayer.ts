import type ForceGraph from "force-graph";
import { hitRadius } from "../lib/graphModel";
import {
  CHARGE_DISTANCE_MAX,
  CHARGE_STRENGTH,
  LABEL_PX,
  LINK_DISTANCE,
  collide,
  gravity,
  planLabels,
  relax,
  starRadius,
  type Adjacency,
  type StarNode,
} from "../lib/graphOverview";
import { paintPlacedLabel, paintStar, truncateLabel, type Theme } from "../lib/graphPaint";

const HOVER_IN_MS = 120;
const HOVER_OUT_MS = 250;
const HIT_PX = 6;
const COARSE_HIT_PX = 12;
/** Width of the hit area of a line. */
const LINE_HIT_PX = 8;
const COARSE_LINE_HIT_PX = 16;

type Charge = { strength(value: number): Charge; distanceMax(value: number): Charge };
type Spring = { distance(value: number): unknown };

export interface Scene {
  theme(): Theme;
  adjacency(): Adjacency;
  /** Visible nodes, ordered by `byDegree`. */
  ranked(): StarNode[];
  emphasized(): string | undefined;
  /** The focused page, marked while nothing is emphasized. */
  root(): string | undefined;
  /** Page handles of the path shown, from its start. */
  route(): string[] | undefined;
  selected(): string | undefined;
  moving(): boolean;
  coarse(): boolean;
}

/** Mouse-only hover with delays: force-graph reports no node during every pan and wheel zoom. */
function hoverIntent(el: HTMLElement, onChange: () => void) {
  let inside = false;
  let dragging = false;
  let reported: string | undefined;
  let applied: string | undefined;
  let enter: ReturnType<typeof setTimeout> | undefined;
  let leave: ReturnType<typeof setTimeout> | undefined;
  const cancel = () => {
    clearTimeout(enter);
    clearTimeout(leave);
    leave = undefined;
  };
  const set = (handle?: string) => {
    if (handle === applied) return;
    applied = handle;
    onChange();
  };
  const aim = (handle?: string) => {
    clearTimeout(enter);
    if (handle !== undefined) {
      cancel();
      if (handle !== applied) enter = setTimeout(() => set(handle), HOVER_IN_MS);
    } else if (applied !== undefined && leave === undefined) {
      leave = setTimeout(() => {
        leave = undefined;
        set(undefined);
      }, HOVER_OUT_MS);
    }
  };
  const onPointer = (e: PointerEvent) => {
    const mouse = e.pointerType === "mouse";
    const entered = mouse && !inside;
    inside = mouse;
    // force-graph fires nothing on re-entry over the node it already reported.
    if (entered && !dragging && reported !== undefined) aim(reported);
  };
  const onLeave = () => {
    inside = false;
    cancel();
    set(undefined);
  };
  el.addEventListener("pointerenter", onPointer, { passive: true });
  el.addEventListener("pointermove", onPointer, { passive: true });
  el.addEventListener("pointerdown", onPointer, { passive: true });
  el.addEventListener("pointerleave", onLeave, { passive: true });
  return {
    current: () => applied,
    report(handle?: string) {
      reported = handle;
      if (inside && !dragging) aim(handle);
    },
    drag(on: boolean) {
      dragging = on;
      if (on) cancel();
      else aim(undefined);
    },
    /** Drops a hover whose node was filtered out. */
    keep(visible: Set<string>) {
      if (reported !== undefined && !visible.has(reported)) reported = undefined;
      if (applied !== undefined && !visible.has(applied)) {
        cancel();
        set(undefined);
      }
    },
    dispose() {
      cancel();
      el.removeEventListener("pointerenter", onPointer);
      el.removeEventListener("pointermove", onPointer);
      el.removeEventListener("pointerdown", onPointer);
      el.removeEventListener("pointerleave", onLeave);
    },
  };
}

/** Everything only the global graph has: forces, circles, labels and hover. */
export function installOverview<N extends StarNode, L extends object>(
  g: ForceGraph<N, L>,
  host: HTMLElement,
  el: HTMLElement,
  scene: Scene,
  onHover: () => void,
) {
  const hover = hoverIntent(el, onHover);
  const widths = new Map<string, number>();

  const centering = g.d3Force("center");
  (g.d3Force("charge") as unknown as Charge).strength(CHARGE_STRENGTH).distanceMax(CHARGE_DISTANCE_MAX);
  (g.d3Force("link") as unknown as Spring).distance(LINK_DISTANCE);
  g.d3Force("gravity", gravity() as unknown as Parameters<typeof g.d3Force>[1]);
  g.d3Force("collide", collide() as unknown as Parameters<typeof g.d3Force>[1]);

  const emphasisOf = (handle: string) => {
    const route = scene.route();
    if (route) {
      if (handle === route[0] || handle === route.at(-1) || handle === scene.selected()) return "focus";
      return route.includes(handle) ? undefined : "dimmed";
    }
    const focus = scene.emphasized();
    if (focus === undefined) return handle === scene.root() ? "focus" : undefined;
    if (handle === focus) return "focus";
    return scene.adjacency().get(focus)?.has(handle) ? undefined : "dimmed";
  };

  g.nodeCanvasObjectMode(() => "replace")
    .nodeCanvasObject((n, ctx, k) => {
      // A frame can run before the layout has placed new nodes; they must not flash at the origin.
      if (n.x === undefined) return;
      paintStar(ctx, n, scene.theme(), k, emphasisOf(n.handle));
    })
    .nodePointerAreaPaint((n, color, ctx, k) => {
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.arc(n.x ?? 0, n.y ?? 0, hitRadius(starRadius(n.degree ?? 0, k), k, scene.coarse() ? COARSE_HIT_PX : HIT_PX), 0, 2 * Math.PI);
      ctx.fill();
    })
    // Lines are painted before pages on the hit canvas, so a page lying over one keeps its click.
    .linkPointerAreaPaint((link, color, ctx, k) => {
      const { source, target } = link as unknown as { source: Partial<StarNode>; target: Partial<StarNode> };
      if (source.x === undefined || target.x === undefined) return;
      ctx.strokeStyle = color;
      ctx.lineWidth = (scene.coarse() ? COARSE_LINE_HIT_PX : LINE_HIT_PX) / k;
      ctx.beginPath();
      ctx.moveTo(source.x, source.y!);
      ctx.lineTo(target.x, target.y!);
      ctx.stroke();
    })
    .onNodeHover((n) => hover.report(n?.handle))
    .onRenderFramePost((ctx, k) => {
      const theme = scene.theme();
      const center = g.centerAt();
      const halfWidth = host.clientWidth / 2 / k;
      const halfHeight = host.clientHeight / 2 / k;
      ctx.save();
      ctx.font = `${LABEL_PX}px ${theme.font}`;
      const labels = planLabels({
        nodes: scene.ranked(),
        adjacency: scene.adjacency(),
        emphasized: scene.emphasized(),
        root: scene.root(),
        route: scene.route(),
        scale: k,
        view: { x0: center.x - halfWidth, y0: center.y - halfHeight, x1: center.x + halfWidth, y1: center.y + halfHeight },
        moving: scene.moving(),
        measure: (name) => {
          let width = widths.get(name);
          if (width === undefined) widths.set(name, (width = ctx.measureText(truncateLabel(name)).width));
          return width;
        },
      });
      // Screen space, so zooming never asks for a new font size.
      const m = ctx.getTransform();
      const dpr = m.a / k;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      for (const { node, x, y, alpha } of labels) {
        ctx.globalAlpha = alpha;
        paintPlacedLabel(ctx, node.name, (m.a * x + m.e) / dpr, (m.d * y + m.f) / dpr, theme, 1);
      }
      ctx.restore();
    });

  return {
    hovered: hover.current,
    relax: () => relax(g.graphData().nodes),
    /** The centering force ignores alpha, so it would shift a held subset. */
    hold: (on: boolean) => void g.d3Force("center", on ? null! : centering!),
    drag: hover.drag,
    keep: hover.keep,
    forgetWidths: () => widths.clear(),
    dispose: hover.dispose,
  };
}

export type Overview = ReturnType<typeof installOverview>;
