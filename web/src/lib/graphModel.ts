import type { GraphLink, GraphNode, GraphParams, GraphResponse, NodeDetail, NodeType } from "../types/api";
import { typeLabel } from "./nodeTypes";

export const NODE_REL_SIZE = 4;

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

/** Pointer target in graph units: the painted radius, never under `minPx` on screen. */
export const hitRadius = (radius: number, scale: number, minPx: number): number => Math.max(radius, minPx / scale);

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

export type CanvasNode = Pick<GraphNode, "handle" | "name" | "node_type"> & { degree?: number };
export type CanvasGraph = { nodes: CanvasNode[]; links: GraphLink[] };

export function localGraph(node: NodeDetail): CanvasGraph {
  const nodes: CanvasNode[] = [{ handle: node.handle, name: node.name, node_type: node.node_type }];
  const links: GraphLink[] = [];
  const seen = new Set([node.handle]);
  for (const edge of node.links) {
    if (seen.has(edge.other_handle)) continue;
    seen.add(edge.other_handle);
    nodes.push({ handle: edge.other_handle, name: edge.other_name, node_type: edge.other_type });
    links.push({ source: node.handle, target: edge.other_handle });
  }
  return { nodes, links };
}

export const ZOOM_MIN = 0.05;
export const ZOOM_MAX = 8;
export const ZOOM_STEP = 1.25;
export const PAN_STEP_PX = 48;
const LABEL_MAX_COUNT = 24;
export const LABEL_MIN_SCALE = 1.6;

export type CameraCommand = { pan: [number, number] } | { zoom: number } | "fit";

const PAN_KEYS: Record<string, [number, number]> = {
  ArrowLeft: [-PAN_STEP_PX, 0],
  ArrowRight: [PAN_STEP_PX, 0],
  ArrowUp: [0, -PAN_STEP_PX],
  ArrowDown: [0, PAN_STEP_PX],
};

export function keyCommand(e: { key: string; ctrlKey: boolean; metaKey: boolean; altKey: boolean }): CameraCommand | null {
  if (e.ctrlKey || e.metaKey || e.altKey) return null;
  const pan = PAN_KEYS[e.key];
  if (pan) return { pan };
  if (e.key === "+" || e.key === "=") return { zoom: ZOOM_STEP };
  if (e.key === "-" || e.key === "_") return { zoom: 1 / ZOOM_STEP };
  return e.key === "0" ? "fit" : null;
}

export const panTarget = (center: { x: number; y: number }, k: number, dx: number, dy: number) => ({
  x: center.x + dx / k,
  y: center.y + dy / k,
});

export const labelsVisible = (count: number, scale: number): boolean => count <= LABEL_MAX_COUNT || scale >= LABEL_MIN_SCALE;
