import type { NodeType } from "../types/api";

const FAMILIES: Record<NodeType, 1 | 2 | 3 | 4 | 5 | 6> = {
  Self: 1,
  Person: 1,
  Place: 2,
  Routine: 2,
  Event: 3,
  Goal: 3,
  OpenThread: 3,
  Theme: 4,
  Value: 4,
  Term: 4,
  Emotion: 5,
  Health: 5,
  Item: 6,
  Brand: 6,
};

export const NODE_TYPES = Object.keys(FAMILIES) as NodeType[];

export const typeLabel = (type: NodeType): string => type.replace(/(?<=[a-z])(?=[A-Z])/g, " ").replace(/^(\w)(.*)$/, (_, a: string, b: string) => a + b.toLowerCase());

export const typeFamily = (type: NodeType): 1 | 2 | 3 | 4 | 5 | 6 => FAMILIES[type];
