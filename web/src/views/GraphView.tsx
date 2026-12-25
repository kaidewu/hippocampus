import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { queryOptions, skipToken, useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { graphQueryOptions } from "../api/graph";
import { DataRegion } from "../components/DataRegion";
import { EmptyState } from "../components/EmptyState";
import { GraphCanvas } from "../components/GraphCanvas";
import { GraphFind } from "../components/GraphFind";
import { GraphFocus } from "../components/GraphFocus";
import { GraphFilters } from "../components/GraphFilters";
import { GraphList } from "../components/GraphList";
import { GraphPath, type PathEnd } from "../components/GraphPath";
import { SourceInspector } from "../components/SourceInspector";
import { handleKey } from "../lib/format";
import { typeLabel } from "../lib/nodeTypes";
import { around, shortestPath, withoutUnlinked, type Reach, type Relation } from "../lib/graphFocus";
import { normalizeGraph } from "../lib/graphParams";
import { hiddenTypes, linksLabel, visibleGraph, type CanvasGraph } from "../lib/graphModel";
import type { GraphParams, GraphResponse, Relationship } from "../types/api";

type Focus = { handle: string; reach: Reach; filters: GraphParams };

const GRAPH_HELP = "Drag to pan, scroll or pinch to zoom. Arrow keys pan, + and − zoom, 0 fits. Select an entity to open it. Select a line for its source.";

const graphLabel = ({ nodes, links }: CanvasGraph, scope: string) =>
  `Graph of ${nodes.length} entities and ${linksLabel(links.length)}${scope}. The entity list below the graph opens each one.`;

const stepsLabel = (steps: number) => `${steps} ${steps === 1 ? "step" : "steps"}`;

const count = (n: number) => n.toLocaleString("en");
const entities = (n: number) => `${count(n)} ${n === 1 ? "entity" : "entities"}`;

const shownLinks = (n: number) => linksLabel(n).replace(String(n), count(n));

function coverage({ nodes, total }: GraphResponse) {
  if (total > nodes.length) return `This snapshot holds the ${count(nodes.length)} most connected of ${entities(total)}.`;
  return nodes.length === 1 ? "This snapshot holds the only entity." : `This snapshot holds all ${entities(nodes.length)}.`;
}

/** Layout positions by handle, never names. In the query cache so that sign out drops them. */
const layoutOptions = queryOptions({
  queryKey: ["graph-layout"] as const,
  queryFn: skipToken,
  initialData: () => new Map<string, { x: number; y: number }>(),
  staleTime: Infinity,
});

export function GraphView() {
  const params: GraphParams = useSearch({ from: "/_app/graph" });
  const navigate = useNavigate();
  const query = useQuery(graphQueryOptions());
  const data = query.data;
  const [focused, setFocused] = useState<Focus | null>(null);
  // A refetch can drop the root.
  const focus = focused && data?.nodes.some((n) => n.handle === focused.handle) ? focused : null;
  const { hide, self, unlinked } = focus?.filters ?? params;
  const root = focus?.handle;
  const reach = focus?.reach;
  const { data: positions } = useQuery(layoutOptions);
  // A new object on every press, so the canvas centers again on the same node.
  const [picked, setPicked] = useState<{ handle: string } | null>(null);
  // A pick reveals its row; entering Focus keeps the map on screen, with the controls under it.
  const scrollTo = useRef<".graph-selection" | ".graph-stage" | null>(null);
  const show = useCallback((handle: string) => {
    scrollTo.current = ".graph-selection";
    setPicked({ handle });
  }, []);
  const main = useRef<HTMLDivElement>(null);
  const [visible, unlinkedCount] = useMemo(() => {
    if (!data) return [null, 0] as const;
    const typed = visibleGraph(data, hiddenTypes({ hide, self }));
    if (root !== undefined && reach !== undefined) return [around(typed, root, reach), 0] as const;
    const shown = unlinked ? withoutUnlinked(typed) : typed;
    return [shown, typed.nodes.length - shown.nodes.length] as const;
  }, [data, hide, self, unlinked, root, reach]);
  // `null` is a closed Connection Explorer. Each choice makes a new object, so the path plays again.
  const [ends, setEnds] = useState<{ from?: string; to?: string } | null>(null);
  const focusNext = useRef<string | null>(null);
  // Its own state: the map must not lay out, replay the path or move the camera for it.
  const [inspected, setInspected] = useState<Relationship[] | null>(null);
  // A refetch can drop a chosen page.
  const from = data?.nodes.find((n) => n.handle === ends?.from);
  const to = data?.nodes.find((n) => n.handle === ends?.to);
  const drawn = (handle?: string) => !!visible?.nodes.some((n) => n.handle === handle);
  const fromHandle = from?.handle;
  const toHandle = to?.handle;
  const steps = useMemo(() => {
    const has = new Set(visible?.nodes.map((n) => n.handle));
    return visible && fromHandle && toHandle && has.has(fromHandle) && has.has(toHandle) ? shortestPath(visible.links, fromHandle, toHandle) : null;
  }, [visible, fromHandle, toHandle]);
  const route = useMemo(() => (steps?.length ? [steps[0]!.from, ...steps.map((s) => s.to)] : undefined), [steps]);
  // Filters changed in Focus are a copy, dropped on leaving.
  const go = (next: GraphParams) => {
    if (focus) setFocused({ ...focus, filters: normalizeGraph({ ...next }) });
    else void navigate({ to: "/graph", search: normalizeGraph({ ...next }), replace: true });
  };
  const open = (handle: string) => void navigate({ to: "/nodes/$key", params: { key: handleKey(handle) } });
  const selected = visible?.nodes.find((n) => n.handle === picked?.handle);
  const rootNode = visible?.nodes.find((n) => n.handle === root);
  const mapElement = () => main.current?.querySelector<HTMLElement>(".graph-canvas") ?? null;
  const focusMap = () => mapElement()?.focus();
  const inspect = (relations: Relation[]) => {
    const page = (handle: string) => {
      const { name, node_type } = data!.nodes.find((n) => n.handle === handle)!;
      return { handle, name, node_type };
    };
    setInspected(relations.map((r) => ({ from: page(r.from), edge_type: r.edge_type, to: page(r.to) })));
  };
  const inspectLine = (source: string, target: string) => {
    const relations = visible && shortestPath(visible.links, source, target)?.[0]?.relations;
    if (!relations?.length) return;
    mapElement()?.focus({ preventScroll: true });
    inspect(relations);
  };
  const clear = () => {
    setPicked(null);
    focusMap();
  };
  const enter = (handle: string) => {
    focusMap();
    scrollTo.current = ".graph-stage";
    setFocused({ handle, reach: 1, filters: focus?.filters ?? params });
  };
  const leave = () => {
    focusMap();
    setFocused(null);
  };

  const pathField = (end: PathEnd) => `.graph-path [data-end="${end}"] input`;
  const openPath = (start?: string) => {
    focusNext.current = pathField(start ? "to" : "from");
    setEnds({ from: start });
  };
  const closePath = () => {
    focusMap();
    setEnds(null);
  };
  const choose = (end: PathEnd, handle: string) => {
    const next = { from: fromHandle, to: toHandle, [end]: handle };
    setEnds(next);
    const other = end === "from" ? "to" : "from";
    if (!next[other]) focusNext.current = pathField(other);
    else if (visible && drawn(next.from) && drawn(next.to) && shortestPath(visible.links, next.from!, next.to!)?.length) {
      setPicked(null);
      focusNext.current = ".graph-canvas";
      scrollTo.current = ".graph-stage";
    } else focusNext.current = pathField(end);
  };

  useEffect(() => {
    const field = focusNext.current;
    if (!field) return;
    focusNext.current = null;
    // The map is scrolled to below, so its focus must not scroll first.
    main.current?.querySelector<HTMLElement>(field)?.focus({ preventScroll: field === ".graph-canvas" });
  });

  useEffect(() => {
    const target = scrollTo.current;
    if (!target) return;
    scrollTo.current = null;
    main.current?.querySelector(target)?.scrollIntoView?.({ block: target === ".graph-stage" ? "start" : "nearest" });
  });

  let scope = unlinkedCount ? ", entities with no links hidden" : "";
  let focusText = "";
  if (focus && rootNode) {
    const group = focus.reach === "group";
    scope = group ? `, the connected group of ${rootNode.name}` : `, within ${stepsLabel(focus.reach as number)} of ${rootNode.name}`;
    focusText = `Focus: ${rootNode.name}, ${group ? "its connected group" : `within ${stepsLabel(focus.reach as number)}`}. `;
  }

  if (route) {
    const name = (handle: string) => data?.nodes.find((n) => n.handle === handle)?.name ?? "";
    scope += `, with a path of ${stepsLabel(route.length - 1)} from ${name(route[0]!)} to ${name(route.at(-1)!)}`;
  }

  const onlySelf = !!data && data.nodes.every((n) => n.node_type === "Self") && self !== "show";
  const none = onlySelf
    ? { message: "Only Self is here so far.", label: "Show Self", act: () => go({ ...params, self: "show" }) }
    : unlinkedCount
      ? { message: "No entity here has a link in this view.", label: "Show entities with no links", act: () => go({ ...params, unlinked: undefined }) }
      : { message: "No entities match these filters.", label: "Show all types", act: () => go({ ...params, hide: undefined }) };

  return (
    <main className="container page graph-page">
      <h1>Graph</h1>
      <div className="graph-frame">
        <div className="graph-side">
          {visible && data && data.nodes.length > 0 && <GraphFind nodes={visible.nodes} onPick={show} />}
          <GraphFilters params={focus?.filters ?? params} onChange={go} focusType={rootNode?.node_type} />
        </div>
        <div
          className="graph-main"
          ref={main}
          onKeyDown={(e) => {
            if (e.key !== "Escape" || e.defaultPrevented) return;
            if (ends) closePath();
            else if (focus) leave();
          }}
        >
          <DataRegion
            query={query}
            label="graph"
            isEmpty={(d) => d.nodes.length === 0}
            empty={{ message: "No entities yet. Agents add them as they remember." }}
          >
            {(d) => {
              if (!visible) return null;
              const shown = visible.nodes.length > 0;
              return (
                <>
                  {shown ? (
                    <>
                      <GraphCanvas
                        graph={visible}
                        onOpen={open}
                        onInspect={inspectLine}
                        label={graphLabel(visible, scope)}
                        help={GRAPH_HELP}
                        highlight={!route && picked?.handle === root ? undefined : picked?.handle}
                        focus={root}
                        reveal={picked}
                        route={route}
                        routeFor={ends ?? undefined}
                        positions={positions}
                      />
                      {ends && (
                        <GraphPath
                          nodes={visible.nodes}
                          from={from}
                          to={to}
                          steps={steps}
                          partial={visible.nodes.length < d.total}
                          onChoose={choose}
                          onClose={closePath}
                          onInspect={(relation) => inspect([relation])}
                        />
                      )}
                      {focus && rootNode && (
                        <GraphFocus name={rootNode.name} reach={focus.reach} onReach={(next) => setFocused({ ...focus, reach: next })} onLeave={leave} />
                      )}
                      <div className="graph-selection">
                        <p role="status">
                          {selected && `Selected: ${selected.name}, ${typeLabel(selected.node_type)}, ${linksLabel(selected.degree)}.`}
                        </p>
                        {selected && (
                          <>
                            <Link to="/nodes/$key" params={{ key: handleKey(selected.handle) }} className="button">Open page</Link>
                            {selected.handle !== root && (
                              <button type="button" onClick={() => enter(selected.handle)}>Focus on this page</button>
                            )}
                            {!ends && <button type="button" onClick={() => openPath(selected.handle)}>Find a path from here</button>}
                            <button type="button" className="ghost" onClick={clear}>Clear selection</button>
                          </>
                        )}
                      </div>
                    </>
                  ) : (
                    <EmptyState message={none.message} action={<button type="button" onClick={none.act}>{none.label}</button>} />
                  )}
                  <p className="graph-status" role="status">
                    {focusText}
                    {entities(visible.nodes.length)} and {shownLinks(visible.links.length)} shown.{" "}
                    {focusText && "Steps follow only links in this view. "}
                    {unlinkedCount > 0 && `${count(unlinkedCount)} with no links in this view ${unlinkedCount === 1 ? "is" : "are"} hidden. `}
                    {coverage(d)}{" "}
                    <Link to="/library" search={{}}>Browse the complete Index</Link>
                  </p>
                  {shown && !ends && (
                    <button type="button" className="graph-path-open" onClick={() => openPath()}>Find a path between two pages</button>
                  )}
                  {shown && <GraphList nodes={visible.nodes} picked={picked?.handle} onShow={show} />}
                </>
              );
            }}
          </DataRegion>
        </div>
      </div>
      {/* Outside .graph-main, where Escape would also close the path or leave Focus. */}
      {inspected && <SourceInspector relationships={inspected} onClose={() => setInspected(null)} fallback={mapElement} />}
    </main>
  );
}
