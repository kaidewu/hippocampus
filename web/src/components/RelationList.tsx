import { duplicateNames } from "../lib/articleLinks";
import { edgeLabel } from "../lib/format";
import { typeLabel } from "../lib/nodeTypes";
import type { CardEdge, EntityRef, Relationship } from "../types/api";
import { ReferenceLink } from "./ReferenceLink";

interface Props {
  name: string;
  links: CardEdge[];
  /** Adds a "Source" button to each row; `subject` is the page the list is about. */
  inspect?: { subject: EntityRef; onInspect: (r: Relationship) => void };
}

export function RelationList({ name, links, inspect }: Props) {
  if (links.length === 0) {
    return <p className="muted">No connections yet. Agents add them when they remember how things relate.</p>;
  }
  const ambiguous = duplicateNames(links, [name]);
  return (
    <ul className="relation-list">
      {links.map((e) => {
        const other = <ReferenceLink handle={e.other_handle} name={e.other_name} type={e.other_type} />;
        const meta = [typeLabel(e.other_type), ambiguous.has(e.other_name) ? e.other_handle : null, e.note]
          .filter(Boolean)
          .join(" · ");
        const source = () => {
          if (!inspect) return null;
          const { subject } = inspect;
          const that = { handle: e.other_handle, name: e.other_name, node_type: e.other_type };
          const [from, to] = e.dir === "out" ? [subject, that] : [that, subject];
          return (
            <button
              type="button"
              className="relation-source"
              aria-label={`Source: ${from.name} ${edgeLabel(e.edge_type)} ${to.name}`}
              onClick={() => inspect.onInspect({ from, edge_type: e.edge_type, to })}
            >
              Source
            </button>
          );
        };
        return (
          <li key={`${e.dir}:${e.edge_type}:${e.other_handle}`}>
            <p>
              {e.dir === "out" ? (
                <>{name} {edgeLabel(e.edge_type)} {other}.</>
              ) : (
                <>{other} {edgeLabel(e.edge_type)} {name}.</>
              )}
            </p>
            <p className="relation-meta">{meta}</p>
            {source()}
          </li>
        );
      })}
    </ul>
  );
}
