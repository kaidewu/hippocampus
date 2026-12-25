import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from "@tanstack/react-router";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Step } from "../lib/graphFocus";
import type { GraphNode } from "../types/api";
import { GraphPath } from "./GraphPath";

const node = (handle: string, name: string, node_type: GraphNode["node_type"] = "Person"): GraphNode => ({ handle, name, node_type, degree: 1 });
const marta = node("n:a1", "Marta Vega");
const clay = node("n:b2", "Clay Studio", "Place");
const quiet = node("n:c3", "Quiet", "Theme");
const nodes = [marta, clay, quiet];
const steps: Step[] = [
  { from: "n:a1", to: "n:b2", relations: [{ from: "n:b2", edge_type: "friend_of", to: "n:a1" }, { from: "n:a1", edge_type: "related_to", to: "n:b2" }] },
  { from: "n:b2", to: "n:c3", relations: [{ from: "n:b2", edge_type: "related_to", to: "n:c3" }] },
];

type Props = ComponentProps<typeof GraphPath>;

async function show(over: Partial<Props> = {}) {
  const props: Props = { nodes, steps: null, partial: false, onChoose: vi.fn(), onClose: vi.fn(), onInspect: vi.fn(), ...over };
  const router = createRouter({
    routeTree: createRootRoute({ component: () => <GraphPath {...props} /> }),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  render(<RouterProvider router={router} />);
  await screen.findByRole("heading", { name: "Connection Explorer" });
  return props;
}
const status = () => document.querySelector(".graph-path-status")!.textContent;

afterEach(() => vi.unstubAllGlobals());

describe("GraphPath", () => {
  it.each<[string, Partial<Props>, string]>([
    ["an endpoint is missing", { from: marta }, "Choose two pages in this view."],
    ["same page twice", { from: marta, to: marta, steps: [] }, "From and To are the same page. Choose two different pages."],
    ["path found", { from: marta, to: quiet, steps }, "A shortest path from Marta Vega to Quiet: 2 steps."],
    ["one step", { from: marta, to: clay, steps: steps.slice(0, 1) }, "A shortest path from Marta Vega to Clay Studio: 1 step."],
    ["endpoint not drawn", { nodes: [marta], from: marta, to: clay, partial: true }, "No path in this view. Clay Studio is hidden by the filters or the focus."],
    ["no route, partial", { from: marta, to: quiet, partial: true }, "No path in this view. Filters, focus or the snapshot limit may hide a connection."],
    ["no route, everything drawn", { from: marta, to: quiet }, "No path in this view. Every entity is shown."],
  ])("status: %s", async (_, over, text) => {
    await show(over);
    expect(status()).toBe(text);
  });

  it("offers the source of each sentence, in its stored direction", async () => {
    const props = await show({ from: marta, to: quiet, steps });
    await userEvent.click(screen.getByRole("button", { name: "Source: Clay Studio friend of Marta Vega" }));
    expect(props.onInspect).toHaveBeenCalledExactlyOnceWith(steps[0]!.relations[0]);
    expect(screen.getAllByRole("button", { name: /^Source:/ })).toHaveLength(3);
  });

  it("lists the steps in order, each sentence in its stored direction, without fetching", async () => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    await show({ from: marta, to: quiet, steps });
    const items = [...document.querySelectorAll("ol > li")];
    expect(items.map((li) => li.querySelector("p")!.textContent)).toEqual(["Marta Vega to Clay Studio Place", "Clay Studio to Quiet Theme"]);
    expect(within(items[0] as HTMLElement).getAllByRole("listitem").map((li) => li.querySelector("span")!.textContent)).toEqual([
      "Clay Studio friend of Marta Vega.",
      "Marta Vega related to Clay Studio.",
    ]);
    const link = screen.getByRole("link", { name: "Clay Studio" });
    expect(link).toHaveAttribute("href", "/nodes/b2");
    await userEvent.hover(link);
    link.focus();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("adds the handle when two pages on the path share a name", async () => {
    await show({ nodes: [marta, clay, node("n:c3", "Marta Vega")], from: marta, to: node("n:c3", "Marta Vega"), steps });
    expect(status()).toBe("A shortest path from Marta Vega (n:a1) to Marta Vega (n:c3): 2 steps.");
    expect(screen.getByText("Clay Studio friend of Marta Vega (n:a1).")).toBeInTheDocument();
  });

  it("chooses either end and closes", async () => {
    const props = await show({ from: marta });
    expect(screen.getByText("No page chosen")).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("To"), "marta");
    await userEvent.click(screen.getByRole("button", { name: /^Marta Vega/ }));
    expect(props.onChoose).toHaveBeenCalledExactlyOnceWith("to", "n:a1");
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(props.onClose).toHaveBeenCalledOnce();
  });
});
