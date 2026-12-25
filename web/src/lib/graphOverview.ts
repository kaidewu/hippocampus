import type { GraphLink } from "../types/api";
import { LABEL_MIN_SCALE, NODE_REL_SIZE, labelsVisible, nodeVal, type CanvasNode } from "./graphModel";

export const CHARGE_STRENGTH = -40;
export const CHARGE_DISTANCE_MAX = 250;
export const LINK_DISTANCE = 30;
export const GRAVITY = 0.06;
export const LABEL_PX = 12;
export const RING_OFFSET_PX = 3;
const LABEL_GAP_PX = 4;
const LABEL_HALO_PX = 3;
const MIN_STAR_PX = 2.5;
const LABEL_STAR_PX = 7;
const LABEL_FADE_PX = 2;
const LABEL_FADE_SCALE = 0.4;
const COLLIDE_PADDING = 2;
const LABEL_TOP_RANK = 12;
const LABEL_CAP = 40;
const LABEL_CAP_MOVING = 8;
const SEED_OFFSET = 8;
const SEED_RING_GAP = 30;
const RELAX_PASSES = 300;
const RELAX_SLACK = 0.1;
const GOLDEN_ANGLE = Math.PI * (3 - Math.sqrt(5));

const baseRadius = (degree: number): number => Math.sqrt(nodeVal(degree)) * NODE_REL_SIZE;

/** Above 100% zoom discs grow slower than the gaps between them; far out they keep a minimum pixel size, up to what collision reserves. */
export const starRadius = (degree: number, scale: number): number => {
  const base = baseRadius(degree);
  if (scale > 1) return base / Math.sqrt(scale);
  return Math.min(base * Math.max(1, MIN_STAR_PX / (NODE_REL_SIZE * scale)), base + COLLIDE_PADDING);
};

/** Largest painted radius at any zoom, so discs never overlap and the layout never depends on the zoom. */
export const collideRadius = (node: { degree?: number }): number => baseRadius(node.degree ?? 0) + COLLIDE_PADDING;

const ramp = (value: number) => Math.min(1, Math.max(0, value));

export type Adjacency = Map<string, Set<string>>;

export function buildAdjacency(links: GraphLink[]): Adjacency {
  const out: Adjacency = new Map();
  const add = (from: string, to: string) => {
    const set = out.get(from);
    if (set) set.add(to);
    else out.set(from, new Set([to]));
  };
  for (const { source, target } of links) {
    add(source, target);
    add(target, source);
  }
  return out;
}

export type Body = { x?: number; y?: number; vx?: number; vy?: number };
export type StarNode = CanvasNode & Body;

export const byDegree = <N extends CanvasNode>(nodes: N[]): N[] => [...nodes].sort((a, b) => (b.degree ?? 0) - (a.degree ?? 0));

const placed = <B extends Body>(n: B): n is B & { x: number; y: number } => Number.isFinite(n.x) && Number.isFinite(n.y);

export type View = { x0: number; y0: number; x1: number; y1: number };
export type PlannedLabel<N> = { node: N; x: number; y: number; alpha: number };
export type LabelInput<N> = {
  /** Visible nodes, already ordered by `byDegree`. */
  nodes: N[];
  adjacency: Adjacency;
  emphasized?: string;
  /** Labeled first while nothing is emphasized. */
  root?: string;
  /** Only these are labeled, both ends first. */
  route?: string[];
  scale: number;
  view: View;
  moving: boolean;
  /** Width in screen px of the text that will be painted. */
  measure: (name: string) => number;
};

export function planLabels<N extends StarNode>({ nodes, adjacency, emphasized, root, route, scale, view, moving, measure }: LabelInput<N>): PlannedLabel<N>[] {
  const focus = emphasized === undefined ? undefined : nodes.find((n) => n.handle === emphasized);
  const near = focus && adjacency.get(focus.handle);
  const ordered = route && [...new Set([route[0]!, route.at(-1)!, ...route])].flatMap((h) => nodes.find((n) => n.handle === h) ?? []);
  const first = ordered ? ordered[0] : (focus ?? (root === undefined ? undefined : nodes.find((n) => n.handle === root)));
  const candidates = ordered
    ? ordered
    : focus
    ? [focus, ...nodes.filter((n) => n !== focus && near?.has(n.handle))]
    : first
      ? [first, ...nodes.filter((n) => n !== first)]
      : nodes;
  const cap = moving ? LABEL_CAP_MOVING : LABEL_CAP;
  const height = (LABEL_PX + LABEL_HALO_PX) / scale;
  const boxes: View[] = [];
  const out: PlannedLabel<N>[] = [];
  for (const [rank, node] of candidates.entries()) {
    if (out.length >= cap) break;
    const forced = node === first;
    if (!placed(node)) continue;
    const alpha =
      route || focus || rank < LABEL_TOP_RANK || labelsVisible(nodes.length, scale)
        ? 1
        : ramp(Math.max((scale - LABEL_MIN_SCALE) / LABEL_FADE_SCALE + 1, (starRadius(node.degree ?? 0, scale) * scale - LABEL_STAR_PX) / LABEL_FADE_PX));
    if (alpha === 0) continue;
    const { x } = node;
    const y = node.y + starRadius(node.degree ?? 0, scale) + ((forced || node.handle === route?.at(-1) ? RING_OFFSET_PX : 0) + LABEL_GAP_PX) / scale;
    if (!forced && (y > view.y1 || y + height < view.y0)) continue;
    const half = (measure(node.name) + LABEL_HALO_PX) / scale / 2;
    const box = { x0: x - half, y0: y, x1: x + half, y1: y + height };
    if (!forced && (box.x0 > view.x1 || box.x1 < view.x0)) continue;
    if (!forced && boxes.some((b) => box.x0 < b.x1 && box.x1 > b.x0 && box.y0 < b.y1 && box.y1 > b.y0)) continue;
    boxes.push(box);
    out.push({ node, x, y, alpha });
  }
  return out;
}

export function gravity(strength = GRAVITY) {
  let bodies: Body[] = [];
  return Object.assign(
    (alpha: number) => {
      for (const n of bodies) {
        n.vx = (n.vx ?? 0) - (n.x ?? 0) * strength * alpha;
        n.vy = (n.vy ?? 0) - (n.y ?? 0) * strength * alpha;
      }
    },
    { initialize: (nodes: Body[]) => void (bodies = nodes) },
  );
}

type Disc = Body & { degree?: number; fx?: number; fy?: number };
type Swept = { body: Disc; r: number; key: number };

/** d3's collision rule (one pass, full strength) over a sort-and-sweep on x, without a quadtree rebuild per tick. */
export function collide() {
  let order: Swept[] = [];
  let reach = 0;
  const predicted = (b: Body) => {
    const x = (b.x ?? NaN) + (b.vx ?? 0);
    return Number.isFinite(x) && Number.isFinite((b.y ?? NaN) + (b.vy ?? 0)) ? x : Infinity;
  };
  // ponytail: one-axis sweep, quadratic when most nodes share an x column; a quadtree if that shows up.
  const force = () => {
    let deepest = 0;
    for (const s of order) s.key = predicted(s.body);
    for (let i = 1; i < order.length; i++) {
      const s = order[i]!;
      let j = i - 1;
      for (; j >= 0 && order[j]!.key > s.key; j--) order[j + 1] = order[j]!;
      order[j + 1] = s;
    }
    for (let i = 0; i < order.length; i++) {
      const { body: a, r: ra, key } = order[i]!;
      if (key === Infinity) break;
      for (let j = i + 1; j < order.length && order[j]!.key - key <= ra + reach; j++) {
        const { body: b, r: rb } = order[j]!;
        const min = ra + rb;
        let x = a.x! + (a.vx ?? 0) - b.x! - (b.vx ?? 0);
        let y = a.y! + (a.vy ?? 0) - b.y! - (b.vy ?? 0);
        if (x === 0 && y === 0) {
          x = 1e-6 * Math.cos((i + j) * GOLDEN_ANGLE);
          y = 1e-6 * Math.sin((i + j) * GOLDEN_ANGLE);
        }
        const square = x * x + y * y;
        if (!(square < min * min)) continue;
        const distance = Math.sqrt(square);
        deepest = Math.max(deepest, min - distance);
        const push = (min - distance) / distance;
        const share = (rb * rb) / (ra * ra + rb * rb);
        a.vx = (a.vx ?? 0) + x * push * share;
        a.vy = (a.vy ?? 0) + y * push * share;
        b.vx = (b.vx ?? 0) - x * push * (1 - share);
        b.vy = (b.vy ?? 0) - y * push * (1 - share);
      }
    }
    return deepest;
  };
  return Object.assign(force, {
    initialize(nodes: Disc[]) {
      order = nodes.map((body) => ({ body, r: collideRadius(body), key: 0 }));
      reach = order.reduce((max, s) => Math.max(max, s.r), 0);
    },
  });
}

/**
 * Finishes what a layout stopped by its time budget left overlapping: collision alone, moving positions directly.
 * Held (dragged) nodes stay put. Returns the passes run.
 */
export function relax(nodes: Disc[]): number {
  const force = collide();
  force.initialize(nodes);
  const rest = () => nodes.forEach((n) => void (n.vx = n.vy = 0));
  let pass = 0;
  for (; pass < RELAX_PASSES; pass++) {
    rest();
    if (force() <= RELAX_SLACK) break;
    for (const n of nodes) {
      if (n.fx !== undefined || !placed(n)) continue;
      n.x += n.vx!;
      n.y += n.vy!;
    }
  }
  rest();
  return pass;
}

/** Moves a point outward on a spiral until its disc is clear of every disc taken so far. */
function freeSpots(cell: number) {
  const grid = new Map<string, { x: number; y: number; r: number }[]>();
  const at = (v: number) => Math.floor(v / cell);
  const clear = (x: number, y: number, r: number) => {
    for (let i = at(x) - 1; i <= at(x) + 1; i++) {
      for (let j = at(y) - 1; j <= at(y) + 1; j++) {
        if (grid.get(`${i},${j}`)?.some((d) => Math.hypot(d.x - x, d.y - y) < d.r + r)) return false;
      }
    }
    return true;
  };
  const take = (x: number, y: number, r: number) => {
    const key = `${at(x)},${at(y)}`;
    const discs = grid.get(key);
    if (discs) discs.push({ x, y, r });
    else grid.set(key, [{ x, y, r }]);
  };
  const find = (x: number, y: number, r: number) => {
    let spot = { x, y };
    for (let k = 1; !clear(spot.x, spot.y, r); k++) {
      const radius = r * Math.sqrt(k);
      spot = { x: x + radius * Math.cos(k * GOLDEN_ANGLE), y: y + radius * Math.sin(k * GOLDEN_ANGLE) };
    }
    take(spot.x, spot.y, r);
    return spot;
  };
  return { take, find };
}

/**
 * Places nodes that have no position, in place: next to placed neighbors, else on a ring around the layout.
 * No layout tick follows, so each one also has to clear the placed nodes and `occupied`, such as filtered-out ones.
 */
export function seedMissing(nodes: StarNode[], links: GraphLink[], occupied: Iterable<Disc> = []): void {
  const known = new Map<string, { x: number; y: number }>();
  for (const n of nodes) if (placed(n)) known.set(n.handle, { x: n.x, y: n.y });
  if (known.size === nodes.length) return;
  const xs = [...known.values()].map((p) => p.x);
  const ys = [...known.values()].map((p) => p.y);
  const bounds = xs.length
    ? { x0: xs.reduce((a, b) => Math.min(a, b)), x1: xs.reduce((a, b) => Math.max(a, b)), y0: ys.reduce((a, b) => Math.min(a, b)), y1: ys.reduce((a, b) => Math.max(a, b)) }
    : { x0: 0, x1: 0, y0: 0, y1: 0 };
  const cx = (bounds.x0 + bounds.x1) / 2;
  const cy = (bounds.y0 + bounds.y1) / 2;
  const ring = Math.hypot(bounds.x1 - bounds.x0, bounds.y1 - bounds.y0) / 2 + SEED_RING_GAP;
  const adjacency = buildAdjacency(links);
  const taken = [...nodes, ...occupied];
  const spots = freeSpots(2 * taken.reduce((max, n) => Math.max(max, collideRadius(n)), 0));
  for (const n of taken) if (placed(n)) spots.take(n.x, n.y, collideRadius(n));
  nodes.forEach((n, i) => {
    if (known.has(n.handle)) return;
    const near = [...(adjacency.get(n.handle) ?? [])].flatMap((h) => known.get(h) ?? []);
    const angle = i * GOLDEN_ANGLE;
    const radius = near.length ? SEED_OFFSET : ring;
    const x = near.length ? near.reduce((sum, p) => sum + p.x, 0) / near.length : cx;
    const y = near.length ? near.reduce((sum, p) => sum + p.y, 0) / near.length : cy;
    Object.assign(n, spots.find(x + radius * Math.cos(angle), y + radius * Math.sin(angle), collideRadius(n)));
  });
}
