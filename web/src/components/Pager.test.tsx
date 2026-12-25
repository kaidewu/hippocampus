import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Pager } from "./Pager";

async function mount(next: string | null, prev: string | null, onTurn?: () => void) {
  const root = createRootRoute({ component: () => <Pager to="/library" params={{ view: "documents", after: "old" }} next={next} prev={prev} onTurn={onTurn} /> });
  const lib = createRoute({ getParentRoute: () => root, path: "/library" });
  const router = createRouter({ routeTree: root.addChildren([lib]), history: createMemoryHistory({ initialEntries: ["/library"] }) });
  await router.load();
  render(<RouterProvider router={router} />);
  await screen.findByRole("navigation", { name: "Pagination" });
}

describe("Pager", () => {
  it("renders both cursors as links and drops the old cursor", async () => {
    await mount("n1", "p1");
    expect(screen.getByRole("link", { name: "Next" }).getAttribute("href")).toMatch(/after=n1/);
    expect(screen.getByRole("link", { name: "Next" }).getAttribute("href")).not.toMatch(/old/);
    expect(screen.getByRole("link", { name: "Previous" }).getAttribute("href")).toMatch(/before=p1/);
  });

  it("renders a missing direction as disabled text, not a link", async () => {
    await mount("n1", null);
    expect(screen.queryByRole("link", { name: "Previous" })).toBeNull();
    expect(screen.getByText("Previous")).toHaveAttribute("aria-disabled", "true");
  });

  it("calls onTurn on a plain click only", async () => {
    const onTurn = vi.fn();
    await mount("n1", null, onTurn);
    const user = userEvent.setup();
    await user.keyboard("{Control>}");
    await user.click(screen.getByRole("link", { name: "Next" }));
    await user.keyboard("{/Control}");
    expect(onTurn).not.toHaveBeenCalled();
    await user.click(screen.getByRole("link", { name: "Next" }));
    expect(onTurn).toHaveBeenCalledTimes(1);
  });

  it("works without onTurn", async () => {
    await mount("n1", null);
    await userEvent.click(screen.getByRole("link", { name: "Next" }));
    expect(screen.getByRole("navigation", { name: "Pagination" })).toBeInTheDocument();
  });

  it("turns a dictionary page", async () => {
    const root = createRootRoute({ component: () => <Pager to="/dictionary" params={{ q: "vess" }} next="n1" prev={null} /> });
    const page = createRoute({ getParentRoute: () => root, path: "/dictionary" });
    const router = createRouter({ routeTree: root.addChildren([page]), history: createMemoryHistory({ initialEntries: ["/dictionary"] }) });
    await router.load();
    render(<RouterProvider router={router} />);
    expect((await screen.findByRole("link", { name: "Next" })).getAttribute("href")).toBe("/dictionary?q=vess&after=n1");
  });

  it("turns a timeline page inside its period", async () => {
    const root = createRootRoute({ component: () => <Pager to="/timeline" params={{ period: "2025-03", node: "abc234" }} next="n1" prev={null} /> });
    const page = createRoute({ getParentRoute: () => root, path: "/timeline" });
    const router = createRouter({ routeTree: root.addChildren([page]), history: createMemoryHistory({ initialEntries: ["/timeline"] }) });
    await router.load();
    render(<RouterProvider router={router} />);
    expect((await screen.findByRole("link", { name: "Next" })).getAttribute("href")).toBe("/timeline?period=2025-03&node=abc234&after=n1");
  });
});
