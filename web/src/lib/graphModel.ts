import type { GraphParams, GraphResponse, NodeType } from "../types/api";
import { typeLabel } from "./nodeTypes";

export const NODE_REL_SIZE = 4;
const MIN_HIT_PX = 6;

export function hiddenTypes(params: GraphParams): Set<NodeType> {
  const hidden = new Set((params.hide ? params.hide.split(",") : []) as NodeType[]);
  if (params.self !== "show") hidden.add("Self");
  return hidden;
}

export function visibleGraph(data: GraphResponse, hidden: Set<NodeType>): Pick<GraphResponse, "nodes" | "links"> {
  const nodes = data.nodes.filter((n) => !hidden.has(n.node_type));
  const keep = new Set(nodes.map((n) => n.handle));
  const links = data.links.filter((l) => keep.has(l.source) && keep.has(l.target));
  return { nodes, links };
}

export const nodeVal = (degree: number): number => 1 + Math.sqrt(degree);

export const hitRadius = (val: number, scale: number): number =>
  Math.max(Math.sqrt(Math.max(0, val)) * NODE_REL_SIZE, MIN_HIT_PX / scale);

export const linksLabel = (n: number): string => `${n} ${n === 1 ? "link" : "links"}`;

export function tip(node: { name: string; node_type: NodeType; degree: number }): HTMLElement {
  const box = document.createElement("div");
  const name = document.createElement("strong");
  name.textContent = node.name;
  const meta = document.createElement("div");
  meta.textContent = `${typeLabel(node.node_type)} · ${linksLabel(node.degree)}`;
  box.append(name, meta);
  return box;
}
