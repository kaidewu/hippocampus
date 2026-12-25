import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useId } from "react";
import { nodeExamplesQueryOptions, nodeQueryOptions } from "../api/nodes";
import { countLabel, handleKey } from "../lib/format";
import { forgottenQueryOptions } from "../queryClient";
import type { NodeDetail } from "../types/api";
import { DataRegion } from "./DataRegion";
import { SourceList } from "./SourceList";
import { TypeBadge } from "./TypeBadge";

const RELATED = 8;
const EXAMPLES = 5;
const NO_KEYS: string[] = [];

function relatedPages(node: NodeDetail, forgotten: string[]) {
  const pages = new Map(node.links.map((l) => [l.other_handle, l]));
  pages.delete(node.handle);
  return [...pages.values()].filter((l) => !forgotten.includes(handleKey(l.other_handle)));
}

function Related({ handle }: { handle: string }) {
  const id = useId();
  const query = useQuery(nodeQueryOptions(handleKey(handle)));
  const forgotten = useQuery(forgottenQueryOptions).data ?? NO_KEYS;
  return (
    <section aria-labelledby={id}>
      <h3 id={id}>Related pages</h3>
      <DataRegion query={query} label="related pages" isEmpty={(d) => relatedPages(d, forgotten).length === 0} empty={{ message: "No related pages recorded." }}>
        {(node) => {
          const pages = relatedPages(node, forgotten);
          const repeated = (name: string) => pages.filter((p) => p.other_name === name).length > 1;
          return (
            <>
              <ul className="dictionary-related">
                {pages.slice(0, RELATED).map((p) => (
                  <li key={p.other_handle}>
                    <Link to="/nodes/$key" params={{ key: handleKey(p.other_handle) }}>{p.other_name}</Link>
                    <TypeBadge type={p.other_type} />
                    {repeated(p.other_name) && <span className="dictionary-handle">{p.other_handle}</span>}
                  </li>
                ))}
              </ul>
              {pages.length > RELATED && (
                <Link to="/nodes/$key" params={{ key: handleKey(node.handle) }} className="dictionary-all">
                  All {countLabel(pages.length)} related pages in the article
                </Link>
              )}
            </>
          );
        }}
      </DataRegion>
    </section>
  );
}

function Examples({ handle }: { handle: string }) {
  const id = useId();
  const query = useQuery(nodeExamplesQueryOptions(handleKey(handle)));
  return (
    <section aria-labelledby={id}>
      <h3 id={id}>Documented examples</h3>
      <DataRegion query={query} label="examples" isEmpty={(d) => d.items.length === 0} empty={{ message: "No documented examples yet." }}>
        {({ items, total }) => (
          <>
            <p className="muted">First line of each document linked to this entry. The expression may appear further on.</p>
            <SourceList items={items.slice(0, EXAMPLES)} showOwner />
            {total > EXAMPLES && (
              <Link to="/nodes/$key" params={{ key: handleKey(handle) }} className="dictionary-all">
                All {countLabel(total)} documents in the article
              </Link>
            )}
          </>
        )}
      </DataRegion>
    </section>
  );
}

export function DictionaryDetails({ handle }: { handle: string }) {
  return (
    <div className="dictionary-details">
      <Related handle={handle} />
      <Examples handle={handle} />
    </div>
  );
}
