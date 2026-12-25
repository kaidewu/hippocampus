import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setMode, setPalette } from "../lib/appearance";
import { ApiError, UnauthorizedError } from "../api/client";
import { createApp } from "../router";
import type { GraphNode, GraphResponse } from "../types/api";

const api = vi.hoisted(() => ({ getGraph: vi.fn(), getSession: vi.fn(), logout: vi.fn() }));
vi.mock("../api/graph", async () => {
  const { queryOptions } = await import("@tanstack/react-query");
  return { getGraph: api.getGraph, graphQueryOptions: () => queryOptions({ queryKey: ["graph"] as const, queryFn: () => api.getGraph() as Promise<GraphResponse> }) };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: api.logout }));

type Call = [string, unknown[]];
const fake = vi.hoisted(() => {
  const state = { calls: [] as Call[] };
  const make = () => {
    const proxy: object = new Proxy({}, {
      get: (_t, name) => {
        if (typeof name === "symbol" || name === "then") return undefined;
        return (...args: unknown[]) => {
          state.calls.push([name, args]);
          if (name === "getGraphBbox") return { x: [0, 10], y: [20, 40] };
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
  links: [{ source: "n:a1", target: "n:b2", relations: [{ dir: "out" as const, edge_type: "related_to" }] }, { source: "n:a1", target: "n:c3", relations: [{ dir: "out" as const, edge_type: "related_to" }] }, { source: "n:s0", target: "n:a1", relations: [{ dir: "out" as const, edge_type: "related_to" }] }],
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
  vi.stubGlobal("matchMedia", (query: string) => ({ matches: query === "(min-width: 64rem)", addEventListener: () => {}, removeEventListener: () => {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const lastData = () => calls("graphData").at(-1)?.[0] as { nodes: (GraphNode & { x?: number; y?: number })[] };
const status = () => document.querySelector<HTMLElement>(".graph-status")!;
const selection = () => document.querySelector<HTMLElement>(".graph-selection [role=status]")!;
const mapGroup = () => screen.findByRole("group", { name: /^Graph of/ });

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
    expect(await screen.findByRole("group", { name: /^Graph of/ })).toBeInTheDocument();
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
    await screen.findByRole("group", { name: /^Graph of/ });
    expect(history.location.search).toBe("");
  });

  it("only Self offers Show Self", async () => {
    api.getGraph.mockResolvedValue({ nodes: [node("n:s0", "Me", "Self", 0)], links: [], total: 1 });
    const { history } = mount("/graph");
    expect(await screen.findByText("Only Self is here so far.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show Self" }));
    await screen.findByRole("group", { name: /^Graph of/ });
    expect(history.location.search).toBe("?self=show");
  });

  it("full state hides Self by default and reports counts", async () => {
    mount("/graph");
    await screen.findByRole("group", { name: /^Graph of/ });
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    expect(lastData().nodes.map((n) => n.handle)).toEqual(["n:a1", "n:b2", "n:c3"]);
    expect(status()).toHaveTextContent("3 entities and 2 links shown. This snapshot holds all 4 entities.");
    expect(screen.getByRole("link", { name: "Browse the complete Index" })).toHaveAttribute("href", "/library");
    const group = screen.getByRole("group", { name: "Graph of 3 entities and 2 links. The entity list below the graph opens each one." });
    expect(group).toHaveAccessibleDescription(/Select an entity to open it\./);
    expect(await screen.findByRole("button", { name: "Fit to view" })).toBeInTheDocument();
    expect(screen.queryByText(/most connected/)).not.toBeInTheDocument();
  });

  it("reports truncation", async () => {
    api.getGraph.mockResolvedValue({ ...data, total: 1500 });
    mount("/graph");
    await mapGroup();
    expect(status()).toHaveTextContent("This snapshot holds the 4 most connected of 1,500 entities.");
    expect(screen.getByRole("link", { name: "Browse the complete Index" })).toHaveAttribute("href", "/library");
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
    await screen.findByRole("group", { name: /^Graph of/ });
    await waitFor(() => expect(calls("onNodeClick")).toHaveLength(1));
    (calls("onNodeClick")[0]![0] as (n: GraphNode) => void)(data.nodes[1]!);
    await waitFor(() => expect(history.location.pathname).toBe("/nodes/a1"));
  });

  it("lists the visible entities when the list opens", async () => {
    mount("/graph");
    await screen.findByRole("group", { name: /^Graph of/ });
    await userEvent.click(screen.getByText("List the 3 entities in view"));
    const rows = within(screen.getByRole("table")).getAllByRole("row").slice(1);
    expect(rows.map((r) => within(r).getByRole("link").textContent)).toEqual(["Marta Vega", "Clay Studio", "Pottery"]);
  });

  it("a refetch with the same payload does not re-layout", async () => {
    const { app } = mount("/graph");
    await screen.findByRole("group", { name: /^Graph of/ });
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    await app.queryClient.invalidateQueries({ queryKey: ["graph"] });
    await waitFor(() => expect(api.getGraph).toHaveBeenCalledTimes(2));
    await app.router.navigate({ to: "/graph", search: { x: "1" } as never, replace: true });
    await new Promise((r) => setTimeout(r, 20));
    expect(calls("graphData")).toHaveLength(1);
  });

  it("theme changes recolor without refetching or rebuilding", async () => {
    mount("/graph");
    await screen.findByRole("group", { name: /^Graph of/ });
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    const colors = () => calls("nodeColor").length;
    const links = () => calls("linkColor").length;
    const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 0)));
    const steps = [() => setMode("dark"), () => setMode("light"), () => setPalette("tide")];
    for (const step of steps) {
      const [c, l] = [colors(), links()];
      act(step);
      await settle();
      expect(colors()).toBe(c + 1);
      expect(links()).toBe(l + 1);
      expect(calls("graphData")).toHaveLength(1);
      expect(api.getGraph).toHaveBeenCalledTimes(1);
    }
    expect(calls("onNodeClick")).toHaveLength(1);
  });

  it("keeps coverage when the filters hide everything", async () => {
    mount("/graph?hide=Person,Place,Theme");
    await screen.findByText("No entities match these filters.");
    expect(status()).toHaveTextContent("0 entities and 0 links shown. This snapshot holds all 4 entities.");
  });

  const showInGraph = async (name: string) => {
    await userEvent.click(await screen.findByText(/List the \d+ entities in view/));
    await userEvent.click(screen.getByRole("button", { name: `Show ${name} in graph` }));
  };

  it("selects from the list, hides with its type and returns with it", async () => {
    mount("/graph");
    await showInGraph("Clay Studio");
    expect(selection()).toHaveTextContent("Selected: Clay Studio, Place, 1 link.");
    expect(screen.getByRole("link", { name: "Open page" })).toHaveAttribute("href", "/nodes/b2");
    expect(screen.getByRole("button", { name: "Show Clay Studio in graph" })).toHaveAttribute("aria-pressed", "true");
    await waitFor(async () => expect(await mapGroup()).toHaveFocus());
    await userEvent.click(screen.getByRole("checkbox", { name: "Place" }));
    await waitFor(() => expect(selection()).toBeEmptyDOMElement());
    expect(screen.queryByRole("link", { name: "Open page" })).toBeNull();
    await userEvent.click(screen.getByRole("checkbox", { name: "Place" }));
    await waitFor(() => expect(selection()).toHaveTextContent("Selected: Clay Studio"));
  });

  it("Clear selection empties the line and moves focus to the map", async () => {
    mount("/graph");
    await showInGraph("Pottery");
    await userEvent.click(screen.getByRole("button", { name: "Clear selection" }));
    expect(selection()).toBeEmptyDOMElement();
    expect(await mapGroup()).toHaveFocus();
    expect(screen.getByRole("button", { name: "Show Pottery in graph" })).toHaveAttribute("aria-pressed", "false");
  });

  const lastHandles = () => lastData().nodes.map((n) => n.handle);
  const focusOn = async (name: string) => {
    await showInGraph(name);
    await userEvent.click(screen.getByRole("button", { name: "Focus on this page" }));
  };
  const leaveButton = () => screen.queryByRole("button", { name: "Leave focus" });

  it("finds a page without opening it or touching the URL, and an empty result keeps the selection", async () => {
    const { history } = mount("/graph");
    const field = await screen.findByLabelText("Find on this map");
    await userEvent.type(field, "clay{Enter}{Enter}");
    expect(selection()).toHaveTextContent("Selected: Clay Studio");
    await userEvent.type(field, "zzz{Enter}");
    expect(screen.getByText(/No match in this view/)).toBeInTheDocument();
    expect(selection()).toHaveTextContent("Selected: Clay Studio");
    expect(history.location.pathname + history.location.search).toBe("/graph");
    expect(api.getGraph).toHaveBeenCalledTimes(1);
  });

  it("enters Focus, keeps list, status and map label in step, and restores on leaving", async () => {
    const { history } = mount("/graph?hide=Theme");
    await focusOn("Clay Studio");
    expect(await mapGroup()).toHaveFocus();
    await waitFor(() => expect(lastHandles()).toEqual(["n:a1", "n:b2"]));
    expect(screen.getByRole("radio", { name: "1 step" })).toBeChecked();
    expect(screen.queryByRole("button", { name: "Focus on this page" })).toBeNull();
    expect(status()).toHaveTextContent("Focus: Clay Studio, within 1 step. 2 entities and 1 link shown. Steps follow only links in this view.");
    expect(await mapGroup()).toHaveAccessibleName(/Graph of 2 entities and 1 link, within 1 step of Clay Studio\./);
    expect(screen.getByText("List the 2 entities in view")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("checkbox", { name: "Theme" }));
    await userEvent.click(screen.getByRole("radio", { name: "Connected group" }));
    await waitFor(() => expect(lastHandles()).toEqual(["n:a1", "n:b2", "n:c3"]));
    expect(screen.getByRole("radio", { name: "Connected group" })).toHaveFocus();
    expect(status()).toHaveTextContent("Focus: Clay Studio, its connected group. 3 entities and 2 links shown.");
    expect(screen.getByRole("checkbox", { name: "Place" })).toBeDisabled();
    expect(history.location.search).toBe("?hide=Theme");

    await userEvent.click(leaveButton()!);
    expect(await mapGroup()).toHaveFocus();
    await waitFor(() => expect(lastHandles()).toEqual(["n:a1", "n:b2"]));
    expect(screen.getByRole("checkbox", { name: "Theme" })).not.toBeChecked();
    expect(selection()).toHaveTextContent("Selected: Clay Studio");
  });

  it("finds only among the pages Focus draws", async () => {
    mount("/graph");
    await focusOn("Clay Studio");
    await userEvent.type(screen.getByLabelText("Find on this map"), "pottery");
    expect(screen.getByText(/No match in this view/)).toBeInTheDocument();
  });

  it("leaves Focus on Escape, and opening an article ends it", async () => {
    const { app } = mount("/graph");
    await focusOn("Pottery");
    await userEvent.keyboard("{Escape}");
    expect(leaveButton()).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Focus on this page" }));
    await app.router.navigate({ to: "/" });
    await app.router.navigate({ to: "/graph" });
    await mapGroup();
    expect(leaveButton()).toBeNull();
  });

  it("treats Focus as off when a refetch drops the root", async () => {
    const { app } = mount("/graph");
    await focusOn("Pottery");
    api.getGraph.mockResolvedValue({ ...data, nodes: data.nodes.slice(0, 3), links: data.links.filter((l) => l.target !== "n:c3") });
    await app.queryClient.invalidateQueries({ queryKey: ["graph"] });
    await waitFor(() => expect(leaveButton()).toBeNull());
    await waitFor(() => expect(lastHandles()).toEqual(["n:a1", "n:b2"]));
  });

  it("hides unlinked pages from the URL and offers them back when nothing else is left", async () => {
    api.getGraph.mockResolvedValue({ ...data, nodes: [...data.nodes, node("n:d4", "Lone", "Item", 9)], total: 5 });
    const { history } = mount("/graph?unlinked=hide");
    await mapGroup();
    await waitFor(() => expect(lastHandles()).toEqual(["n:a1", "n:b2", "n:c3"]));
    expect(status()).toHaveTextContent("3 entities and 2 links shown. 1 with no links in this view is hidden.");
    expect(await mapGroup()).toHaveAccessibleName(/entities with no links hidden/);
    await userEvent.click(screen.getByRole("checkbox", { name: "Person" }));
    expect(await screen.findByText("No entity here has a link in this view.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show entities with no links" }));
    await waitFor(() => expect(history.location.search).toBe("?hide=Person"));
  });

  const place = async () => {
    await mapGroup();
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    lastData().nodes.forEach((n, i) => Object.assign(n, { x: 10 + i, y: 20 + i }));
    fake.state.calls.length = 0;
  };
  const coordinates = async () => {
    await mapGroup();
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    return lastData().nodes.map((n) => [n.x, n.y]);
  };

  it("keeps positions across leaving and returning", async () => {
    const { app } = mount("/graph");
    await place();
    await app.router.navigate({ to: "/" });
    await waitFor(() => expect(screen.queryByRole("group", { name: /^Graph of/ })).toBeNull());
    await app.router.navigate({ to: "/graph" });
    expect(await coordinates()).toEqual([[10, 20], [11, 21], [12, 22]]);
  });

  it("forgets positions on sign out", async () => {
    api.logout.mockImplementation(async () => {
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
    });
    const { app, history } = mount("/graph");
    await place();
    await userEvent.click(screen.getByRole("button", { name: "Sign out", hidden: true }));
    await waitFor(() => expect(history.location.pathname).toBe("/login"));
    fake.state.calls.length = 0;
    api.getSession.mockResolvedValue({ expires_in_secs: 100 });
    await app.router.navigate({ to: "/graph" });
    expect(await coordinates()).toEqual([[undefined, undefined], [undefined, undefined], [undefined, undefined]]);
  });

  const explorer = () => screen.queryByRole("heading", { name: "Connection Explorer" });
  const pathStatus = () => document.querySelector(".graph-path-status")!;
  const openButton = () => screen.queryByRole("button", { name: "Find a path between two pages" });
  const openPath = async () => {
    await mapGroup();
    await userEvent.click(openButton()!);
  };
  const end = (label: "From" | "To") => screen.getByLabelText(label);
  const pick = async (label: "From" | "To", name: string) => {
    await userEvent.type(end(label), name);
    await userEvent.click(within(end(label).parentElement!).getByRole("button", { name: new RegExp(`^${name}`) }));
  };

  it("moves focus to the next field, then to the map once there is a path", async () => {
    const { history } = mount("/graph");
    await openPath();
    expect(openButton()).toBeNull();
    expect(end("From")).toHaveFocus();
    await pick("From", "Clay Studio");
    expect(end("To")).toHaveFocus();
    await pick("To", "Clay Studio");
    expect(end("To")).toHaveFocus();
    expect(pathStatus()).toHaveTextContent("From and To are the same page.");
    await waitFor(() => expect(calls("graphData")).toHaveLength(1));
    fake.state.calls.length = 0;
    await pick("To", "Pottery");
    expect(await mapGroup()).toHaveFocus();
    expect(pathStatus()).toHaveTextContent("A shortest path from Clay Studio to Pottery: 2 steps.");
    expect(await mapGroup()).toHaveAccessibleName(/, with a path of 2 steps from Clay Studio to Pottery\./);
    expect(selection()).toBeEmptyDOMElement();
    expect(calls("graphData")).toHaveLength(0);
    expect(history.location.pathname + history.location.search).toBe("/graph");
    expect(api.getGraph).toHaveBeenCalledTimes(1);
  });

  it("starts from the selection, and Escape closes the list, then the panel, then Focus", async () => {
    mount("/graph");
    await focusOn("Clay Studio");
    await userEvent.click(screen.getByRole("button", { name: "Find a path from here" }));
    expect(end("To")).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Find a path from here" })).toBeNull();
    await userEvent.type(end("To"), "marta");
    await userEvent.keyboard("{Escape}");
    expect(explorer()).not.toBeNull();
    await userEvent.keyboard("{Escape}");
    expect(explorer()).toBeNull();
    expect(await mapGroup()).toHaveFocus();
    expect(leaveButton()).not.toBeNull();
    await userEvent.keyboard("{Escape}");
    expect(leaveButton()).toBeNull();
  });

  it("closes with the button, and opens empty again", async () => {
    mount("/graph");
    await openPath();
    await pick("From", "Pottery");
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(await mapGroup()).toHaveFocus();
    await userEvent.click(openButton()!);
    expect(end("From")).toHaveFocus();
    expect(screen.getAllByText("No page chosen")).toHaveLength(2);
  });


  it.each([
    ["with a path open", async () => {
      await openPath();
      await pick("From", "Clay Studio");
      await pick("To", "Pottery");
    }, () => explorer()],
    ["inside Focus", async () => focusOn("Clay Studio"), () => leaveButton()],
  ])("inspects a line %s without moving the map, and Escape stays in the dialog", async (_, arrange, kept) => {
    const fetch = vi.fn(() => new Promise<Response>(() => {}));
    vi.stubGlobal("fetch", fetch);
    mount("/graph");
    await mapGroup();
    await waitFor(() => expect(calls("onLinkClick")).toHaveLength(1));
    await arrange();
    await waitFor(() => expect(calls("graphData").length).toBeGreaterThan(0));
    await act(() => new Promise((r) => setTimeout(r, 50)));
    expect(fetch).not.toHaveBeenCalled();
    const click = calls("onLinkClick")[0]![0] as (...args: unknown[]) => void;
    fake.state.calls.length = 0;
    act(() => click({ source: "n:a1", target: "n:b2" }, { clientX: 0, clientY: 0 }, { clientX: 0, clientY: 0 }));
    const dialog = await screen.findByRole("dialog", { name: "Source of this relationship" });
    expect(within(dialog).getByText("Marta Vega related to Clay Studio.")).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledWith("/api/relation?type=related_to&from=a1&to=b2", expect.anything());
    within(dialog).getByRole("button", { name: "Close" }).focus();
    await userEvent.keyboard("{Escape}");
    expect(kept()).not.toBeNull();
    await userEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(await mapGroup()).toHaveFocus();
    for (const name of ["graphData", "centerAt", "zoom"]) expect(calls(name), name).toHaveLength(0);
  });

  it("keeps a hidden endpoint and brings its path back, without moving focus", async () => {
    mount("/graph");
    await openPath();
    await pick("From", "Clay Studio");
    await pick("To", "Pottery");
    const theme = screen.getByRole("checkbox", { name: "Theme" });
    await userEvent.click(theme);
    expect(pathStatus()).toHaveTextContent("No path in this view. Pottery is hidden by the filters or the focus.");
    await userEvent.click(theme);
    expect(pathStatus()).toHaveTextContent("Clay Studio to Pottery: 2 steps.");
    expect(theme).toHaveFocus();
  });

  it("searches only inside Focus, and only what is drawn", async () => {
    api.getGraph.mockResolvedValue({
      ...data,
      links: [...data.links, { source: "n:b2", target: "n:s0", relations: [{ dir: "out", edge_type: "related_to" }] }].filter((l) => l.target !== "n:c3"),
    });
    mount("/graph");
    await focusOn("Clay Studio");
    await openPath();
    await pick("From", "Clay Studio");
    await userEvent.type(end("To"), "pottery");
    expect(screen.getByText(/No match in this view/)).toBeInTheDocument();
    await userEvent.clear(end("To"));
    await pick("To", "Marta Vega");
    expect(pathStatus()).toHaveTextContent("1 step.");
  });

  it("does not route through a hidden page", async () => {
    mount("/graph?hide=Person");
    await openPath();
    await pick("From", "Clay Studio");
    await pick("To", "Pottery");
    expect(end("To")).toHaveFocus();
    expect(pathStatus()).toHaveTextContent("No path in this view. Filters, focus or the snapshot limit may hide a connection.");
  });

  it("treats a page that a refetch dropped as not chosen", async () => {
    const { app } = mount("/graph");
    await openPath();
    await pick("From", "Clay Studio");
    await pick("To", "Pottery");
    api.getGraph.mockResolvedValue({ ...data, nodes: data.nodes.slice(0, 3), links: data.links.filter((l) => l.target !== "n:c3") });
    await app.queryClient.invalidateQueries({ queryKey: ["graph"] });
    await waitFor(() => expect(pathStatus()).toHaveTextContent("Choose two pages in this view."));
  });
});
