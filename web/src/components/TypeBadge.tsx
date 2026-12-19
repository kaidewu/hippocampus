import type { NodeType } from "../types/api";
import { typeFamily, typeLabel } from "../lib/nodeTypes";

export function TypeBadge({ type }: { type: NodeType }) {
  return (
    <span className="type-badge">
      <span className={`type-swatch family-${typeFamily(type)}`} aria-hidden="true" />
      {typeLabel(type)}
    </span>
  );
}
