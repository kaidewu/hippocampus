import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { GraphNode, GraphResponse } from "../types/api";

const api = vi.hoisted(() => ({ getGraph: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/graph", async () => {
  const { queryOptions } = await import("@tanstack/react-query");
  return { getGraph: api.getGraph, graphQueryOptions: () => queryOptions({ queryKey: ["graph"] as const, queryFn: () => api.getGraph() as Promise<GraphResponse> }) };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

type Call = [string, unknown[]];
const fake = vi.hoisted(() => {
  const state = { calls: [] as Call[] };
  const make = () => {
    const proxy: object = new Proxy({}, {
      get: (_t, name) => {
        if (typeof name === "symbol" || name === "then") return undefined;
        return (...args: unknown[]) => {
          state.calls.push([name, args]);
          return proxy;
        };
      },
    });
    return proxy;
  };
  return { state, make };
});
vi.mock("force-graph", () => ({ default: function ForceGraph() { return fake.make(); } }));
const calls = (name: string) => fake.state.calls.filter(([n]) => n === name).map(([, args]) => args);

const node = (handle: string, name: string, node_type: GraphNode["node_type"], degree: number): GraphNode => ({ handle, name, node_type, degree });
const data: GraphResponse = {
  nodes: [node("n:s0", "Me", "Self", 3), node("n:a1", "Marta Vega", "Person", 2), node("n:b2", "Clay Studio", "Place", 1), node("n:c3", "Pottery", "Theme", 1)],
  links: [{ source: "n:a1", target: "n:b2" }, { source: "n:a1", target: "n:c3" }, { source: "n:s0", target: "n:a1" }],
  total: 4,
};

function mount(path: string) {
  const history = createMemoryHistory({ initialEntries: [path] });
  const app = createApp(history);
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return { history, app };
}

beforeEach(() => {
  vi.resetAllMocks();
  fake.state.calls.length = 0;
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.getGraph.mockImplementation(() => Promise.resolve(structuredClone(data)));
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const lastData = () => calls("graphData").at(-1)?.[0] as { nodes: GraphNode[] };

describe("GraphView", () => {
  it("loading", async () => {
    api.getGraph.mockReturnValue(new Promise(() => {}));
    mount("/graph");
    expect(await screen.findByRole("status", { name: "Loading graph" })).toBeInTheDocument();
  });

  it("error with Retry", async () => {
    api.getGraph.mockRejectedValueOnce(new ApiError(404, null));
    mount("/graph");
    expect(await screen.findByText("Could not load graph.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("img")).toBeInTheDocument();
  });

  it("empty", async () => {
    api.getGraph.mockResolvedValue({ nodes: [], links: [], total: 0 });
    mount("/graph");
    expect(await screen.findByText("No entities yet. Agents add them as they remember.")).toBeInTheDocument();
  });

  it("filters hiding everything offer Show all types", async () => {
    const { history } = mount("/graph?hide=Person,Place,Theme");
    expect(await screen.findByText("No entities match these filters.")).toBeInTheDocument();
    const buttons = screen.getAllByRole("button", { name: "Show all types" });
    await userEvent.click(buttons[buttons.length - 1]!);
    await screen.findByRole("img");
    expect(history.location.search).toBe("");
  });

  it("only Self offers Show Self", async () => {
    api.getGraph.mockResolvedValue({ nodes: [node("n:s0", "Me", "Self", 0)], links: [], total: 1 });
    const { history } = mount("/graph");
    expect(await screen.findByText("Only Self is here so far.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show Self" }));
    await screen.findByRole("img");
    expect(history.location.search).toBe("?self=show");
  });

  it("full state hides Self by default and reports counts", async () => {
    mount("/graph");
    await screen.findByRole("img");
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    expect(lastData().nodes.map((n) => n.handle)).toEqual(["n:a1", "n:b2", "n:c3"]);
    expect(screen.getByRole("status")).toHaveTextContent("3 entities and 2 links shown.");
    expect(screen.queryByText(/most connected/)).not.toBeInTheDocument();
  });

  it("reports truncation", async () => {
    api.getGraph.mockResolvedValue({ ...data, total: 1500 });
    mount("/graph");
    expect(await screen.findByText(/Showing the 4 most connected of 1,500 entities/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Browse every entity in the Library." })).toHaveAttribute("href", "/library");
  });

  it("toggling a type replaces the URL", async () => {
    const { history } = mount("/graph");
    await userEvent.click(await screen.findByRole("checkbox", { name: "Theme" }));
    await waitFor(() => expect(history.location.search).toBe("?hide=Theme"));
    expect(history.length).toBe(1);
    await waitFor(() => expect(lastData().nodes.map((n) => n.handle)).toEqual(["n:a1", "n:b2"]));
  });

  it("opens node detail on canvas click", async () => {
    const { history } = mount("/graph");
    await screen.findByRole("img");
    await waitFor(() => expect(calls("onNodeClick")).toHaveLength(1));
    (calls("onNodeClick")[0]![0] as (n: GraphNode) => void)(data.nodes[1]!);
    await waitFor(() => expect(history.location.pathname).toBe("/nodes/a1"));
  });

  it("lists the visible entities when the list opens", async () => {
    mount("/graph");
    await screen.findByRole("img");
    await userEvent.click(screen.getByText("List the 3 entities in view"));
    const rows = within(screen.getByRole("table")).getAllByRole("row").slice(1);
    expect(rows.map((r) => within(r).getByRole("link").textContent)).toEqual(["Marta Vega", "Clay Studio", "Pottery"]);
  });

  it("a refetch with the same payload does not re-layout", async () => {
    const { app } = mount("/graph");
    await screen.findByRole("img");
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    await app.queryClient.invalidateQueries({ queryKey: ["graph"] });
    await waitFor(() => expect(api.getGraph).toHaveBeenCalledTimes(2));
    await app.router.navigate({ to: "/graph", search: { x: "1" } as never, replace: true });
    await new Promise((r) => setTimeout(r, 20));
    expect(calls("graphData")).toHaveLength(1);
  });
});
