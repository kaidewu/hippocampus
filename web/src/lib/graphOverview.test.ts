import { describe, expect, it } from "vitest";
import { buildAdjacency, byDegree, collide, collideRadius, gravity, planLabels, relax, seedMissing, starRadius, type LabelInput, type StarNode } from "./graphOverview";

const ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz";
const handle = (i: number) => `n:a0b0${ALPHABET[Math.floor(i / 32)]}${ALPHABET[i % 32]}`;
const star = (i: number, degree = 1, x = i * 200, y = 0): StarNode => ({ handle: handle(i), name: `Vel ${i}`, node_type: "Person", degree, x, y });
const many = (count: number) => Array.from({ length: count }, (_, i) => star(i, count - i));
const WIDE = { x0: -1e6, y0: -1e6, x1: 1e6, y1: 1e6 };
const plan = (nodes: StarNode[], over: Partial<LabelInput<StarNode>> = {}) =>
  planLabels({ nodes, adjacency: new Map(), scale: 1, view: WIDE, moving: false, measure: () => 40, ...over }).map((l) => l.node.handle);

describe("starRadius", () => {
  it.each([0.05, 0.2, 1, 8])("grows with degree within the collision radius at zoom %s", (k) => {
    const radii = [0, 1, 4, 100, 400].map((d) => starRadius(d, k));
    expect(radii).toEqual([...radii].sort((a, b) => a - b));
    expect(new Set(radii).size).toBe(radii.length);
    [0, 1, 4, 100, 400].forEach((d, i) => expect(radii[i]).toBeLessThanOrEqual(collideRadius({ degree: d })));
  });

  it("keeps a minimum pixel size far out until the collision radius caps it", () => {
    expect(starRadius(0, 0.5) * 0.5).toBeCloseTo(2.5);
    expect(starRadius(0, 0.05)).toBe(collideRadius({ degree: 0 }));
  });

  it("grows slower than the gaps when zooming in", () => {
    expect(starRadius(9, 4)).toBeCloseTo(starRadius(9, 1) / 2);
    expect(starRadius(9, 1.0001)).toBeCloseTo(starRadius(9, 1), 2);
    expect(collideRadius({ degree: 9 })).toBe(starRadius(9, 1) + 2);
  });
});

describe("adjacency and gravity", () => {
  it("is symmetric", () => {
    const adj = buildAdjacency([{ source: handle(0), target: handle(1) }]);
    expect([...adj.get(handle(0))!]).toEqual([handle(1)]);
    expect([...adj.get(handle(1))!]).toEqual([handle(0)]);
  });

  it("pulls toward the origin once initialized", () => {
    const bodies = [{ x: 100, y: -50, vx: 0, vy: 0 }, { x: 0, y: 0, vx: 0, vy: 0 }];
    const force = gravity(0.1);
    force.initialize(bodies);
    force(1);
    expect(bodies[0]).toMatchObject({ vx: -10, vy: 5 });
    expect(Math.abs(bodies[1]!.vx) + Math.abs(bodies[1]!.vy)).toBe(0);
  });
});

describe("planLabels", () => {
  it("orders by degree and places below the node", () => {
    const nodes = byDegree([star(0, 1), star(1, 9)]);
    expect(plan(nodes)).toEqual([handle(1), handle(0)]);
    const [first] = planLabels({ nodes, adjacency: new Map(), scale: 1, view: WIDE, moving: false, measure: () => 40 });
    expect(first!.x).toBe(200);
    expect(first!.y).toBeCloseTo(starRadius(9, 1) + 4);
  });

  it("skips overlaps, off-screen labels and unplaced nodes", () => {
    expect(plan([star(0, 3, 0), star(1, 2, 10), star(2, 1, 500)])).toEqual([handle(0), handle(2)]);
    expect(plan([star(0, 3, 0), star(1, 2, 5000)], { view: { x0: -100, y0: -100, x1: 100, y1: 100 } })).toEqual([handle(0)]);
    expect(plan([{ ...star(0), x: undefined }, star(1)])).toEqual([handle(1)]);
  });

  it("labels the root first and in full, leaving the others to the zoom", () => {
    const nodes = Array.from({ length: 30 }, (_, i) => star(i, 0));
    const labels = planLabels({ nodes, adjacency: new Map(), root: handle(29), scale: 1, view: WIDE, moving: false, measure: () => 40 });
    expect(labels[0]!.node.handle).toBe(handle(29));
    expect(labels[0]!.alpha).toBe(1);
    expect(labels[0]!.y).toBeCloseTo(starRadius(0, 1) + 7);
    expect(labels).toHaveLength(12);
  });

  it("caps at 40, or 8 while moving", () => {
    expect(plan(many(100), { scale: 2 })).toHaveLength(40);
    expect(plan(many(100), { scale: 2, moving: true })).toHaveLength(8);
  });

  it("reveals more names as the reader zooms in", () => {
    const nodes = Array.from({ length: 30 }, (_, i) => star(i, 0));
    expect(plan(nodes)).toHaveLength(12);
    expect(plan(nodes, { scale: 1.6 })).toHaveLength(30);
    expect(plan(nodes, { scale: 1.75 })).toHaveLength(30);
  });

  it("fades names in with zoom instead of popping them", () => {
    const nodes = Array.from({ length: 30 }, (_, i) => star(i, 0));
    const alphas = (scale: number) =>
      planLabels({ nodes, adjacency: new Map(), scale, view: WIDE, moving: false, measure: () => 40 }).map((l) => l.alpha);
    expect(alphas(1.2)).toHaveLength(12);
    expect(alphas(1.4)[0]).toBe(1);
    expect(alphas(1.4)[20]).toBeCloseTo(0.5);
    expect(alphas(1.6)[20]).toBe(1);
  });

  it("shows only the emphasis and its neighbors, emphasized first even off screen", () => {
    const nodes = many(100);
    const adjacency = buildAdjacency([{ source: handle(99), target: handle(50) }, { source: handle(99), target: handle(1) }]);
    const view = { x0: -100, y0: -100, x1: 11000, y1: 100 };
    expect(plan(nodes, { adjacency, emphasized: handle(99), view })).toEqual([handle(99), handle(1), handle(50)]);
    expect(plan(nodes, { adjacency, emphasized: handle(99), view: { x0: -9, y0: -9, x1: 9, y1: 9 } })).toEqual([handle(99)]);
  });

  it("puts the emphasized label below its ring", () => {
    const node = star(0, 100);
    const [label] = planLabels({ nodes: [node], adjacency: new Map(), emphasized: node.handle, scale: 1, view: WIDE, moving: false, measure: () => 40 });
    expect(label!.y).toBeCloseTo(starRadius(100, 1) + 3 + 4);
  });

  it("labels only the route, both ends first", () => {
    const nodes = [star(0), star(1), star(2), star(3)].map((n, i) => ({ ...n, x: i * 500 }));
    const route = [handle(2), handle(3), handle(1)];
    expect(plan(nodes, { route, root: handle(0) })).toEqual([handle(2), handle(1), handle(3)]);
  });

  it("ignores an emphasis that is filtered out", () => {
    expect(plan([star(0)], { emphasized: handle(9) })).toEqual([handle(0)]);
  });
});

describe("seedMissing", () => {
  const bare = (i: number): StarNode => ({ ...star(i), x: undefined, y: undefined });

  it("seeds near placed neighbors, rings the isolated and leaves placed nodes alone", () => {
    const nodes = [star(0, 1, -100, 0), star(1, 1, 100, 0), bare(2), bare(3), { ...bare(4), x: Number.NaN, y: 0 }];
    seedMissing(nodes, [{ source: handle(2), target: handle(0) }, { source: handle(2), target: handle(1) }]);
    expect(nodes[0]).toMatchObject({ x: -100, y: 0 });
    expect(Math.hypot(nodes[2]!.x!, nodes[2]!.y!)).toBeCloseTo(8);
    for (const n of nodes.slice(3)) expect(Math.hypot(n.x!, n.y!)).toBeCloseTo(130);
    expect(nodes[3]!.x).not.toBeCloseTo(nodes[4]!.x!);
  });

  it("stays finite when nothing is placed", () => {
    const nodes = [bare(0), bare(1)];
    seedMissing(nodes, [{ source: handle(0), target: handle(1) }]);
    expect(nodes.every((n) => Number.isFinite(n.x) && Number.isFinite(n.y))).toBe(true);
  });

  it("moves a seed clear of placed and filtered-out discs, without moving either", () => {
    const nodes = [star(0, 1, 0, 0), bare(1)];
    const hidden = star(2, 300, 8, 0);
    seedMissing(nodes, [{ source: handle(1), target: handle(0) }], [hidden]);
    for (const other of [nodes[0]!, hidden]) {
      expect(Math.hypot(nodes[1]!.x! - other.x!, nodes[1]!.y! - other.y!)).toBeGreaterThanOrEqual(collideRadius(nodes[1]!) + collideRadius(other));
    }
    expect([nodes[0]!.x, nodes[0]!.y, hidden.x, hidden.y]).toEqual([0, 0, 8, 0]);
  });
});

describe("collide", () => {
  const still = (i: number, x: number, y = 0, degree = 1): StarNode => ({ ...star(i, degree, x, y), vx: 0, vy: 0 });
  const run = (nodes: StarNode[], ticks = 30) => {
    const force = collide();
    force.initialize(nodes);
    for (let t = 0; t < ticks; t++) {
      force();
      for (const n of nodes) {
        n.x! += n.vx! *= 0.6;
        n.y! += n.vy! *= 0.6;
      }
    }
  };
  const closest = (nodes: StarNode[]) =>
    Math.min(...nodes.flatMap((a, i) => nodes.slice(i + 1).map((b) => Math.hypot(a.x! - b.x!, a.y! - b.y!) - collideRadius(a) - collideRadius(b))));

  it("separates overlapping discs of different sizes", () => {
    const nodes = [still(0, 0, 0, 100), still(1, 3), still(2, -2, 4), still(3, 1, -3, 9)];
    run(nodes);
    expect(closest(nodes)).toBeGreaterThan(-0.5);
  });

  it("separates coincident nodes and stays finite", () => {
    const nodes = Array.from({ length: 12 }, (_, i) => still(i, 5, 5));
    run(nodes, 200);
    expect(nodes.every((n) => Number.isFinite(n.x) && Number.isFinite(n.y))).toBe(true);
    expect(closest(nodes)).toBeGreaterThan(-0.5);
  });

  it("ignores non-finite positions without losing the pairs around them", () => {
    const nodes = [still(0, 0), still(1, Number.NaN), still(2, 1), still(3, 2, Number.POSITIVE_INFINITY)];
    run(nodes);
    expect(closest([nodes[0]!, nodes[2]!])).toBeGreaterThan(-0.5);
    for (const n of [nodes[0]!, nodes[2]!]) expect(Number.isFinite(n.vx! + n.vy!)).toBe(true);
  });

  it("leaves distant nodes alone", () => {
    const nodes = [still(0, 0), still(1, 500), still(2, 0, 500)];
    run(nodes);
    expect(nodes.map((n) => [n.x, n.y])).toEqual([[0, 0], [500, 0], [0, 500]]);
  });
});

describe("relax", () => {
  const pile = () => Array.from({ length: 30 }, (_, i): StarNode & { fx?: number } => star(i, i % 5, i % 6, Math.floor(i / 6)));
  const deepest = (nodes: StarNode[]) =>
    Math.max(...nodes.flatMap((a, i) => nodes.slice(i + 1).map((b) => collideRadius(a) + collideRadius(b) - Math.hypot(a.x! - b.x!, a.y! - b.y!))));

  it("clears a pile without leaving velocity, then costs nothing", () => {
    const nodes = pile();
    expect(relax(nodes)).toBeLessThan(300);
    expect(deepest(nodes)).toBeLessThan(0.5);
    expect(nodes.every((n) => n.vx === 0 && n.vy === 0)).toBe(true);
    expect(relax(nodes)).toBe(0);
  });

  it("does not move a held node", () => {
    const nodes = pile();
    Object.assign(nodes[0]!, { fx: nodes[0]!.x, fy: nodes[0]!.y });
    relax(nodes);
    expect([nodes[0]!.x, nodes[0]!.y]).toEqual([0, 0]);
    expect(deepest(nodes)).toBeLessThan(0.5);
  });

  it("stops at its bound when held nodes overlap", () => {
    const nodes = [0, 1].map((i) => ({ ...star(i, 1, i, 0), fx: i, fy: 0 }));
    expect(relax(nodes)).toBe(300);
  });
});
