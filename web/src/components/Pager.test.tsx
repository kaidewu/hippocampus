import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Pager } from "./Pager";

async function mount(next: string | null, prev: string | null) {
  const root = createRootRoute({ component: () => <Pager to="/library" params={{ view: "documents", after: "old" }} next={next} prev={prev} /> });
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
});
