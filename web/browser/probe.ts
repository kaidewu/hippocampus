import type { Page } from "@playwright/test";

export interface Frame {
  t: number;
  at: number;
  work: number;
  painted: boolean;
  moved: boolean;
}

export interface Probe {
  frames: Frame[];
  /** Graph coordinates of the nodes in paint order, which is the visible array order. */
  nodes: number[];
  /** Painted radius of each entry of `nodes`, in graph units. */
  radii: number[];
  links: number;
  /** Links stroked wider than 1.5 screen px in the last painted frame. */
  wide: number;
  zoom: number;
  offset: { x: number; y: number };
  nonFinite: number;
  /** Faded fills and text calls of the last painted frame. */
  dimmed: number;
  labels: number;
  longTasks: { at: number; ms: number }[];
}

declare global {
  interface Window {
    __probe: Probe;
  }
}

/** Runs inside the page through addInitScript, so it must stay self-contained. */
export function installProbe(): void {
  const probe: Probe = { frames: [], nodes: [], radii: [], links: 0, wide: 0, zoom: 1, offset: { x: 0, y: 0 }, nonFinite: 0, dimmed: 0, labels: 0, longTasks: [] };
  window.__probe = probe;
  let current: Frame | null = null;
  let drawn: number[] = [];
  let sizes: number[] = [];
  let links = 0;
  let wide = 0;
  let dimmed = 0;
  let labels = 0;

  const flush = () => {
    if (!current?.painted || drawn.length === 0) return;
    current.moved = drawn.length !== probe.nodes.length || drawn.some((v, i) => Math.abs(v - probe.nodes[i]!) > 0.01);
    probe.nodes = drawn;
    probe.radii = sizes;
    probe.links = links;
    probe.wide = wide;
    probe.dimmed = dimmed;
    probe.labels = labels;
  };
  const nativeFrame = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (callback) =>
    nativeFrame((t) => {
      if (current?.t !== t) {
        current = { t, at: performance.now(), work: 0, painted: false, moved: false };
        probe.frames.push(current);
        drawn = [];
        sizes = [];
        links = 0;
        wide = 0;
        dimmed = 0;
        labels = 0;
      }
      const start = performance.now();
      try {
        callback(t);
      } finally {
        current.work += performance.now() - start;
        flush();
      }
    });

  const proto = CanvasRenderingContext2D.prototype;
  // A filled path is one node (arc, or a polygon whose vertices average to its center). A stroked path with lines is links.
  let points: [number, number][] = [];
  let center: [number, number] | null = null;
  let lines = 0;
  let radius = 0;
  const reset = () => {
    points = [];
    center = null;
    lines = 0;
    radius = 0;
  };
  // Vertex means carry float noise that varies with the zoom.
  const round = (v: number) => Math.round(v * 1000) / 1000;
  const wrap = (name: "beginPath" | "arc" | "moveTo" | "lineTo" | "fill" | "stroke") => {
    const native = proto[name] as (this: CanvasRenderingContext2D, ...args: number[]) => void;
    (proto as unknown as Record<string, typeof native>)[name] = function (this: CanvasRenderingContext2D, ...args: number[]) {
      // The pointer canvas is never attached to the document.
      if (current && this.canvas.isConnected) {
        if (name === "beginPath") reset();
        else if (name === "fill") {
          const n = points.length;
          const at = center ?? (n ? [points.reduce((s, p) => s + p[0], 0) / n, points.reduce((s, p) => s + p[1], 0) / n] : null);
          if (at) {
            drawn.push(round(at[0]!), round(at[1]!));
            sizes.push(radius);
          }
          if (at && this.globalAlpha < 1) dimmed++;
          reset();
        } else if (name === "stroke") {
          links += lines;
          if ((this.lineWidth * this.getTransform().a) / window.devicePixelRatio > 1.5) wide += lines;
          reset();
        } else {
          const x = args[0]!;
          const y = args[1]!;
          // force-graph can paint a frame before it has placed new nodes; canvas ignores those calls.
          if (x === undefined || y === undefined) return native.apply(this, args);
          if (!Number.isFinite(x) || !Number.isFinite(y)) probe.nonFinite++;
          if (!current.painted) {
            const m = this.getTransform();
            probe.zoom = m.a / window.devicePixelRatio;
            probe.offset = { x: m.e / window.devicePixelRatio, y: m.f / window.devicePixelRatio };
            current.painted = true;
          }
          if (name === "arc") {
            center = [x, y];
            radius = args[2]!;
          } else points.push([x, y]);
          if (name === "lineTo") lines++;
        }
      }
      native.apply(this, args);
    };
  };
  (["beginPath", "arc", "moveTo", "lineTo", "fill", "stroke"] as const).forEach(wrap);
  const fillText = proto.fillText;
  proto.fillText = function (this: CanvasRenderingContext2D, ...args) {
    if (current && this.canvas.isConnected) labels++;
    fillText.apply(this, args);
  };

  new PerformanceObserver((list) => {
    for (const e of list.getEntries()) probe.longTasks.push({ at: e.startTime, ms: e.duration });
  }).observe({ type: "longtask", buffered: true });
}

export const readProbe = (page: Page) =>
  page.evaluate(() => {
    const { nodes, links, wide, zoom, offset, nonFinite, dimmed, labels, longTasks } = window.__probe;
    return { nodes: nodes.length / 2, links, wide, zoom, offset, nonFinite, dimmed, labels, longTasks };
  });

/** Graph coordinates of each drawn node, in the order of the visible node array. */
export const nodePositions = (page: Page) =>
  page.evaluate(() => {
    const { nodes } = window.__probe;
    return Array.from({ length: nodes.length / 2 }, (_, i) => [nodes[i * 2]!, nodes[i * 2 + 1]!] as [number, number]);
  });

export const paintedCount = (page: Page) => page.evaluate(() => window.__probe.frames.filter((f) => f.painted).length);

/** Time of the last frame whose node coordinates differed from the one before: the last layout tick. */
export const lastMove = (page: Page) => page.evaluate(() => window.__probe.frames.filter((f) => f.moved).at(-1)?.at ?? 0);

export const now = (page: Page) => page.evaluate(() => performance.now());

export async function framesDuring(page: Page, ms: number): Promise<number> {
  const before = await page.evaluate(() => window.__probe.frames.length);
  await page.waitForTimeout(ms);
  return (await page.evaluate(() => window.__probe.frames.length)) - before;
}

/** Resolves once no layout tick or camera motion has painted anything new for `quiet` ms. */
export async function settled(page: Page, quiet = 700): Promise<void> {
  const state = () =>
    page.evaluate(() => {
      const { nodes, zoom, offset } = window.__probe;
      return nodes.length === 0 ? "" : JSON.stringify([nodes, zoom, offset]);
    });
  let previous = "";
  for (let i = 0; i < 60; i++) {
    const next = await state();
    if (next !== "" && next === previous) return;
    previous = next;
    await page.waitForTimeout(quiet);
  }
  throw new Error("graph never settled");
}

/** Node pairs whose painted circles intersect by more than `tolerance` graph units. */
export const overlaps = (page: Page, tolerance: number) =>
  page.evaluate((slack) => {
    const { nodes, radii } = window.__probe;
    let count = 0;
    for (let i = 0; i < radii.length; i++) {
      for (let j = i + 1; j < radii.length; j++) {
        if (Math.hypot(nodes[2 * i]! - nodes[2 * j]!, nodes[2 * i + 1]! - nodes[2 * j + 1]!) < radii[i]! + radii[j]! - slack) count++;
      }
    }
    return count;
  }, tolerance);

/** Viewport position of the node painted at `index`. */
export function screenPosition(page: Page, index: number): Promise<{ x: number; y: number }> {
  return page.evaluate((i) => {
    const { nodes, zoom, offset } = window.__probe;
    const box = document.querySelector(".graph-canvas canvas")!.getBoundingClientRect();
    return { x: box.left + offset.x + nodes[i * 2]! * zoom, y: box.top + offset.y + nodes[i * 2 + 1]! * zoom };
  }, index);
}
