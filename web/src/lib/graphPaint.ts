import type { CanvasNode } from "./graphModel";
import { NODE_REL_SIZE } from "./graphModel";
import { LABEL_PX, RING_OFFSET_PX, starRadius } from "./graphOverview";
import { typeFamily } from "./nodeTypes";

export type Theme = {
  fills: string[];
  edge: string;
  /** Global graph links at rest; lighter than `edge`. */
  link: string;
  ink: string;
  muted: string;
  /** Global graph links away from the emphasized node. */
  dimmed: string;
  accent: string;
  paper: string;
  font: string;
};

type PaintNode = CanvasNode & { x?: number; y?: number };
type Colorable<N> = {
  nodeColor(fn: (n: N) => string): unknown;
  linkColor(fn: (l: PaintLink) => string): unknown;
  linkWidth(fn: (l: PaintLink) => number): unknown;
};
/** force-graph swaps each endpoint handle for its node object once the data is loaded. */
type LinkEnd = string | { handle: string };
type PaintLink = { source: LinkEnd; target: LinkEnd };

const LABEL_MAX_CHARS = 28;
const HIGHLIGHT_LINK_WIDTH = 2;
const OVERVIEW_LINK_WIDTH = 0.6;
const DIMMED_ALPHA = 0.25;
export const CENTER_VAL = 3;
export const NEIGHBOR_VAL = 1.5;

const FORCED = "(forced-colors: active)";

function systemColor(keyword: string): string {
  const probe = document.createElement("span");
  probe.style.color = keyword;
  document.body.append(probe);
  const value = getComputedStyle(probe).color;
  probe.remove();
  return value || keyword;
}

function forcedTheme(font: string): Theme {
  const ink = systemColor("CanvasText");
  const muted = systemColor("GrayText");
  return {
    fills: Array<string>(6).fill(ink),
    edge: muted,
    link: muted,
    ink,
    muted,
    dimmed: muted,
    accent: systemColor("LinkText"),
    paper: systemColor("Canvas"),
    font,
  };
}

export function readTheme(): Theme {
  const css = getComputedStyle(document.documentElement);
  const token = (name: string) => css.getPropertyValue(name).trim();
  if (window.matchMedia?.(FORCED).matches) return forcedTheme(token("--font-body"));
  return {
    fills: [1, 2, 3, 4, 5, 6].map((i) => token(`--node-${i}`)),
    edge: token("--graph-edge"),
    link: token("--graph-link"),
    ink: token("--color-ink"),
    muted: token("--color-muted"),
    dimmed: `color-mix(in srgb, ${token("--color-rule")} 40%, transparent)`,
    accent: token("--color-accent-2"),
    paper: token("--color-paper"),
    font: token("--font-body"),
  };
}

const linkKey = (a: string, b: string) => (a < b ? `${a} ${b}` : `${b} ${a}`);

/** The first `count` lines of a route, matched in either direction. */
export const litPairs = (route: string[], count: number): Set<string> =>
  new Set(route.slice(1, count + 1).map((handle, i) => linkKey(route[i]!, handle)));

export function applyColors<N extends Pick<CanvasNode, "handle" | "node_type">>(g: Colorable<N>, theme: Theme, center?: string, highlight?: string, lit?: Set<string>) {
  g.nodeColor((n) => (center === undefined ? (theme.fills[typeFamily(n.node_type) - 1] ?? "") : n.handle === center ? theme.accent : theme.muted));
  const handleOf = (end: LinkEnd) => (typeof end === "string" ? end : end.handle);
  const touches = (l: PaintLink) =>
    lit ? lit.has(linkKey(handleOf(l.source), handleOf(l.target))) : highlight !== undefined && (handleOf(l.source) === highlight || handleOf(l.target) === highlight);
  const overview = center === undefined;
  const rest = !overview ? theme.edge : highlight === undefined && !lit ? theme.link : theme.dimmed;
  g.linkColor((l) => (touches(l) ? theme.accent : rest));
  g.linkWidth((l) => (touches(l) ? HIGHLIGHT_LINK_WIDTH : overview ? OVERVIEW_LINK_WIDTH : 1));
}

export const truncateLabel = (name: string): string => {
  const chars = [...name];
  return chars.length > LABEL_MAX_CHARS ? `${chars.slice(0, LABEL_MAX_CHARS).join("")}…` : name;
};

function paintAccentRing(ctx: CanvasRenderingContext2D, n: PaintNode, theme: Theme, scale: number, val: number) {
  ctx.beginPath();
  ctx.arc(n.x ?? 0, n.y ?? 0, Math.sqrt(val) * NODE_REL_SIZE + RING_OFFSET_PX / scale, 0, 2 * Math.PI);
  ctx.strokeStyle = theme.accent;
  ctx.lineWidth = 1 / scale;
  ctx.stroke();
}

export function paintCenterRing(ctx: CanvasRenderingContext2D, n: PaintNode, theme: Theme, scale: number) {
  paintAccentRing(ctx, n, theme, scale, CENTER_VAL);
}

export function paintHighlightRing(ctx: CanvasRenderingContext2D, n: PaintNode, theme: Theme, scale: number) {
  paintAccentRing(ctx, n, theme, scale, NEIGHBOR_VAL);
}

export function paintPlacedLabel(ctx: CanvasRenderingContext2D, name: string, x: number, y: number, theme: Theme, scale: number, px = LABEL_PX) {
  const text = truncateLabel(name);
  ctx.font = `${px / scale}px ${theme.font}`;
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  ctx.lineJoin = "round";
  ctx.lineWidth = 3 / scale;
  ctx.strokeStyle = theme.paper;
  ctx.strokeText(text, x, y);
  ctx.fillStyle = theme.ink;
  ctx.fillText(text, x, y);
}

export function paintLabel(ctx: CanvasRenderingContext2D, n: PaintNode, theme: Theme, scale: number, isCenter: boolean) {
  const radius = Math.sqrt(isCenter ? CENTER_VAL : NEIGHBOR_VAL) * NODE_REL_SIZE;
  paintPlacedLabel(ctx, n.name, n.x ?? 0, (n.y ?? 0) + radius + 4 / scale, theme, scale, isCenter ? 13 : 12);
}

/** Global graph node: a circle in the family color. `focus` adds the accent ring, `dimmed` fades it. */
export function paintStar(ctx: CanvasRenderingContext2D, n: PaintNode, theme: Theme, scale: number, emphasis?: "focus" | "dimmed") {
  const x = n.x ?? 0;
  const y = n.y ?? 0;
  const r = starRadius(n.degree ?? 0, scale);
  if (emphasis === "dimmed") ctx.globalAlpha = DIMMED_ALPHA;
  ctx.beginPath();
  ctx.arc(x, y, r, 0, 2 * Math.PI);
  ctx.fillStyle = theme.fills[typeFamily(n.node_type) - 1] ?? "";
  ctx.fill();
  if (emphasis === "focus") {
    ctx.beginPath();
    ctx.arc(x, y, r + RING_OFFSET_PX / scale, 0, 2 * Math.PI);
    ctx.strokeStyle = theme.accent;
    ctx.lineWidth = 1 / scale;
    ctx.stroke();
  }
  ctx.globalAlpha = 1;
}
