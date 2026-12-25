import type { GraphLink, GraphNode, GraphResponse, StoredLink } from "../types/api";
import { buildAdjacency } from "./graphOverview";

export type Reach = 1 | 2 | 3 | "group";
export type VisibleGraph = Pick<GraphResponse, "nodes" | "links">;

/** Each reached page with the page that reached it, breadth first in link order. */
function search(links: GraphLink[], root: string, steps = Infinity): Map<string, string | null> {
  const adjacency = buildAdjacency(links);
  const parents = new Map<string, string | null>([[root, null]]);
  let frontier = [root];
  for (let step = 0; step < steps && frontier.length; step++) {
    const next: string[] = [];
    for (const handle of frontier) {
      for (const other of adjacency.get(handle) ?? []) {
        if (parents.has(other)) continue;
        parents.set(other, handle);
        next.push(other);
      }
    }
    frontier = next;
  }
  return parents;
}

export const reachable = (links: GraphLink[], root: string, steps = Infinity): Set<string> => new Set(search(links, root, steps).keys());

/** Stored direction, as handles. */
export type Relation = { from: string; edge_type: string; to: string };
/** Walking direction. */
export type Step = { from: string; to: string; relations: Relation[] };

function relationsBetween(links: StoredLink[], a: string, b: string): Relation[] {
  return links
    .filter((l) => (l.source === a && l.target === b) || (l.source === b && l.target === a))
    .flatMap((l) =>
      l.relations.map(({ dir, edge_type }) =>
        dir === "out" ? { from: l.source, edge_type, to: l.target } : { from: l.target, edge_type, to: l.source },
      ),
    );
}

export function shortestPath(links: StoredLink[], from: string, to: string): Step[] | null {
  if (from === to) return [];
  const parents = search(links, from);
  if (!parents.has(to)) return null;
  const steps: Step[] = [];
  for (let at = to, back = parents.get(at); back != null; at = back, back = parents.get(at)) {
    steps.unshift({ from: back, to: at, relations: relationsBetween(links, back, at) });
  }
  return steps;
}

function induced({ nodes, links }: VisibleGraph, keep: Set<string>): VisibleGraph {
  return { nodes: nodes.filter((n) => keep.has(n.handle)), links: links.filter((l) => keep.has(l.source) && keep.has(l.target)) };
}

export const around = (graph: VisibleGraph, root: string, reach: Reach): VisibleGraph =>
  induced(graph, reachable(graph.links, root, reach === "group" ? Infinity : reach));

/** Judged by the links drawn here, not by `degree`, which counts hidden and out-of-snapshot ones. */
export function withoutUnlinked(graph: VisibleGraph): VisibleGraph {
  return induced(graph, new Set(graph.links.flatMap((l) => [l.source, l.target])));
}

const fold = (text: string) => text.normalize("NFD").replace(/\p{Diacritic}/gu, "").toLowerCase().trim();

const startsWord = (name: string, wanted: string) => {
  for (let at = name.indexOf(wanted); at > 0; at = name.indexOf(wanted, at + 1)) {
    if (!/[\p{L}\p{N}]/u.test(name[at - 1]!)) return true;
  }
  return false;
};

export function findByName(nodes: GraphNode[], text: string): GraphNode[] {
  const wanted = fold(text);
  if (!wanted) return [];
  const ranked: GraphNode[][] = [[], [], [], []];
  for (const node of nodes) {
    const name = fold(node.name);
    const at = name.indexOf(wanted);
    if (at < 0) continue;
    ranked[name === wanted ? 0 : at === 0 ? 1 : startsWord(name, wanted) ? 2 : 3]!.push(node);
  }
  return ranked.flat();
}
