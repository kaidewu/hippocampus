import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { GraphNode } from "../types/api";
import { GraphList } from "./GraphList";

const nodes: GraphNode[] = [
  { handle: "n:bbb", name: "Zed", node_type: "Place", degree: 1 },
  { handle: "n:aaa", name: "Ada", node_type: "Person", degree: 3 },
  { handle: "n:ccc", name: "Bob", node_type: "Person", degree: 1 },
];

async function setup(picked?: string, onShow = vi.fn()) {
  const root = createRootRoute({ component: () => <GraphList nodes={nodes} picked={picked} onShow={onShow} /> });
  const node = createRoute({ getParentRoute: () => root, path: "/nodes/$key", component: () => null });
  const router = createRouter({ routeTree: root.addChildren([node]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  render(<RouterProvider router={router} />);
  await screen.findByText("List the 3 entities in view");
}

describe("GraphList", () => {
  it("renders no rows while closed", async () => {
    await setup();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("opens to rows sorted by degree then name, linking to node detail", async () => {
    await setup();
    await userEvent.click(screen.getByText("List the 3 entities in view"));
    await waitFor(() => expect(screen.getByRole("table", { name: "Entities in view, most connected first. Links counts every stored link." })).toBeInTheDocument());
    const links = screen.getAllByRole("link").map((l) => [l.textContent, l.getAttribute("href")]);
    expect(links).toEqual([["Ada", "/nodes/aaa"], ["Bob", "/nodes/ccc"], ["Zed", "/nodes/bbb"]]);
    expect(screen.getAllByText("Person")).toHaveLength(2);
    expect(screen.getByText("3")).toBeInTheDocument();
  });

  it("names each row button and marks the picked one", async () => {
    const onShow = vi.fn();
    await setup("n:aaa", onShow);
    await userEvent.click(screen.getByText("List the 3 entities in view"));
    expect(await screen.findByRole("button", { name: "Show Ada in graph" })).toHaveAttribute("aria-pressed", "true");
    const other = screen.getByRole("button", { name: "Show Zed in graph" });
    expect(other).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(other);
    expect(onShow).toHaveBeenCalledWith("n:bbb");
  });
});
