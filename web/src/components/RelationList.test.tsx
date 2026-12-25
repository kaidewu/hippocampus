import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen, within } from "@testing-library/react";
import type { ComponentProps } from "react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { CardEdge } from "../types/api";
import { ReferenceContext } from "./ReferenceLink";
import { RelationList } from "./RelationList";

const edge = (over: Partial<CardEdge>): CardEdge => ({
  dir: "out", edge_type: "friend_of", other_handle: "n:7kq2m9", other_name: "Bea", other_type: "Person", note: null, ...over,
});

async function mount(links: CardEdge[], active: string | null = null, inspect?: ComponentProps<typeof RelationList>["inspect"]) {
  const value = { article: null, active, shownId: null, previewId: "p", show() {}, hide() {} };
  const root = createRootRoute({
    component: () => (
      <ReferenceContext.Provider value={value}>
        <RelationList name="Alder" links={links} inspect={inspect} />
      </ReferenceContext.Provider>
    ),
  });
  const node = createRoute({ getParentRoute: () => root, path: "/nodes/$key" });
  const index = createRoute({ getParentRoute: () => root, path: "/" });
  const router = createRouter({ routeTree: root.addChildren([node, index]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  await router.load();
  render(<RouterProvider router={router} />);
}

describe("RelationList", () => {
  it("renders sentences in stored direction with the other node as the link", async () => {
    await mount([edge({}), edge({ dir: "in", edge_type: "works_with", other_handle: "n:c3d4e5", other_name: "Ced", note: "Shared shed" })]);
    const items = await screen.findAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(items[0]!).toHaveTextContent("Alder friend of Bea.");
    expect(within(items[0]!).getByRole("link", { name: "Bea" })).toHaveAttribute("href", "/nodes/7kq2m9");
    expect(items[1]!.querySelector("p")?.textContent).toBe("Ced works with Alder.");
    expect(items[1]!.querySelector("p a")).toHaveTextContent("Ced");
    expect(items[1]!).toHaveTextContent("Person · Shared shed");
  });

  it("marks only the link to the active page", async () => {
    await mount([edge({}), edge({ other_handle: "n:c3d4e5", other_name: "Ced" })], "n:7kq2m9");
    expect(await screen.findByRole("link", { name: "Bea" })).toHaveAttribute("data-current");
    expect(screen.getByRole("link", { name: "Ced" })).not.toHaveAttribute("data-current");
  });

  it("renders one item per direction when one type exists both ways to the same node", async () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    await mount([edge({}), edge({ dir: "in" })]);
    expect(await screen.findAllByRole("listitem")).toHaveLength(2);
    expect(spy).not.toHaveBeenCalled();
    spy.mockRestore();
  });

  it("adds no separator when the note is absent", async () => {
    await mount([edge({})]);
    const meta = (await screen.findByRole("listitem")).querySelector(".relation-meta");
    expect(meta?.textContent).toBe("Person");
  });

  it("shows handles only for same-name neighbors", async () => {
    await mount([
      edge({ other_name: "Ana", other_handle: "n:a1a1a1" }),
      edge({ other_name: "Ana", other_handle: "n:a2a2a2" }),
      edge({}),
    ]);
    const items = await screen.findAllByRole("listitem");
    expect(items[0]!).toHaveTextContent("Person · n:a1a1a1");
    expect(items[1]!).toHaveTextContent("Person · n:a2a2a2");
    expect(items[2]!).not.toHaveTextContent("n:7kq2m9");
  });

  it("shows the empty copy and no list", async () => {
    await mount([]);
    expect(await screen.findByText(/No connections yet/)).toBeInTheDocument();
    expect(screen.queryByRole("list")).toBeNull();
  });

  it("offers each row's source in stored direction, only when asked to", async () => {
    await mount([edge({})]);
    expect(await screen.findByRole("listitem")).not.toHaveTextContent("Source");
  });

  it("builds the relationship from the direction of the row", async () => {
    const onInspect = vi.fn();
    const subject = { handle: "n:a1a1a1", name: "Alder", node_type: "Person" as const };
    await mount([edge({}), edge({ dir: "in", other_handle: "n:c3d4e5", other_name: "Ced" })], null, { subject, onInspect });
    await userEvent.click(await screen.findByRole("button", { name: "Source: Alder friend of Bea" }));
    expect(onInspect).toHaveBeenLastCalledWith({ from: subject, edge_type: "friend_of", to: { handle: "n:7kq2m9", name: "Bea", node_type: "Person" } });
    await userEvent.click(screen.getByRole("button", { name: "Source: Ced friend of Alder" }));
    expect(onInspect).toHaveBeenLastCalledWith({ from: { handle: "n:c3d4e5", name: "Ced", node_type: "Person" }, edge_type: "friend_of", to: subject });
  });

  it("renders untrusted note text as text", async () => {
    await mount([edge({ note: "<b>x</b>" })]);
    const item = await screen.findByRole("listitem");
    expect(item).toHaveTextContent("<b>x</b>");
    expect(item.querySelector("b")).toBeNull();
  });
});
