import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { CardEdge } from "../types/api";
import { LinkTables } from "./LinkTables";

const edge = (over: Partial<CardEdge>): CardEdge => ({
  dir: "out", edge_type: "friend_of", other_handle: "n:7kq2m9", other_name: "Bea", other_type: "Person", note: null, ...over,
});

async function mount(links: CardEdge[]) {
  const root = createRootRoute({ component: () => <LinkTables name="Alder" links={links} /> });
  const node = createRoute({ getParentRoute: () => root, path: "/nodes/$key" });
  const index = createRoute({ getParentRoute: () => root, path: "/" });
  const router = createRouter({ routeTree: root.addChildren([node, index]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  await router.load();
  render(<RouterProvider router={router} />);
}

describe("LinkTables", () => {
  it("renders both directions with captions, links and a dash for a missing note", async () => {
    await mount([edge({}), edge({ dir: "in", other_handle: "n:c3d4e5", other_name: "Ced", note: "since school" })]);
    const from = await screen.findByRole("table", { name: "Links from Alder" });
    expect(within(from).getByRole("link", { name: "Bea" })).toHaveAttribute("href", "/nodes/7kq2m9");
    expect(within(from).getByText("friend of")).toBeInTheDocument();
    expect(within(from).getByText("—")).toBeInTheDocument();
    const to = screen.getByRole("table", { name: "Links to Alder" });
    expect(within(to).getByText("since school")).toBeInTheDocument();
  });

  it("omits an empty direction table", async () => {
    await mount([edge({})]);
    await screen.findByRole("table", { name: "Links from Alder" });
    expect(screen.queryByRole("table", { name: "Links to Alder" })).toBeNull();
  });

  it("shows the empty copy when there are no links", async () => {
    await mount([]);
    expect(await screen.findByText(/No links yet/)).toBeInTheDocument();
    expect(screen.queryByRole("table")).toBeNull();
  });

  it("renders untrusted note text as text", async () => {
    await mount([edge({ note: "<b>x</b>" })]);
    const table = await screen.findByRole("table");
    expect(within(table).getByText("<b>x</b>")).toBeInTheDocument();
    expect(table.querySelector("b")).toBeNull();
  });
});
