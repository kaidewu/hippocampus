import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { TrailState, TrailStep } from "../lib/trail";
import { MemoryTrail } from "./MemoryTrail";

const alder: TrailStep = { handle: "n:abc123", name: "Alder" };
const bea: TrailStep = { handle: "n:bea777", name: "Bea" };
const ced: TrailStep = { handle: "n:ced888", name: "Ced" };

async function mount(trail: TrailState) {
  const root = createRootRoute({
    component: () => (
      <main>
        <MemoryTrail trail={trail} />
      </main>
    ),
  });
  const node = createRoute({ getParentRoute: () => root, path: "/nodes/$key" });
  const index = createRoute({ getParentRoute: () => root, path: "/" });
  const router = createRouter({ routeTree: root.addChildren([node, index]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  await router.load();
  render(<RouterProvider router={router} />);
  await screen.findByRole("main");
  return router;
}

describe("MemoryTrail", () => {
  it("renders nothing for one step", async () => {
    await mount({ epoch: "e1", steps: [alder] });
    expect(screen.queryByRole("navigation")).toBeNull();
    expect(screen.queryByText("Alder")).toBeNull();
  });

  it("lists the steps in order with the current one as plain text", async () => {
    await mount({ epoch: "e1", steps: [alder, bea, ced] });
    const nav = screen.getByRole("navigation", { name: "Memory trail" });
    const items = within(nav).getAllByRole("listitem");
    expect(items.map((li) => li.textContent)).toEqual(["Alder", "Bea", "Ced"]);
    expect(within(nav).getAllByRole("link").map((a) => a.getAttribute("href"))).toEqual(["/nodes/abc123", "/nodes/bea777"]);
    expect(within(nav).getByText("Ced")).toHaveAttribute("aria-current", "page");
    expect(within(nav).queryByRole("link", { name: "Ced" })).toBeNull();
  });

  it("carries the displayed trail when a step is followed", async () => {
    const trail = { epoch: "e1", steps: [alder, bea, ced] };
    const router = await mount(trail);
    await userEvent.click(screen.getByRole("link", { name: "Alder" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/nodes/abc123"));
    expect(router.state.location.state.trail).toEqual(trail);
  });

  it("renders a name with markup as text", async () => {
    await mount({ epoch: "e1", steps: [{ ...alder, name: "<b>Alder</b>" }, bea] });
    expect(screen.getByRole("link", { name: "<b>Alder</b>" }).querySelector("b")).toBeNull();
  });
});
