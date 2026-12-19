import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "../api/client";
import { createApp } from "../router";

const api = vi.hoisted(() => ({ getSession: vi.fn(), login: vi.fn(), logout: vi.fn() }));
vi.mock("../api/session", () => api);

function mount(path: string) {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(
    <QueryClientProvider client={app.queryClient}>
      <RouterProvider router={app.router} />
    </QueryClientProvider>,
  );
  return app;
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.logout.mockResolvedValue(undefined);
});

describe("AppShell", () => {
  it("shows six named nav links and marks the active one", async () => {
    mount("/library");
    const nav = await screen.findByRole("navigation", { name: "Primary" });
    const names = ["Search", "Library", "Graph", "Conversations", "Activity", "Settings"];
    for (const name of names) expect(nav).toContainElement(screen.getByRole("link", { name }));
    expect(within(nav).getAllByRole("link")).toHaveLength(6);
    expect(screen.getByRole("link", { name: "Library" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Search" })).not.toHaveAttribute("aria-current");
  });

  it("Sign out calls logout, clears the cache and lands on /login", async () => {
    const app = mount("/search");
    api.logout.mockImplementation(async () => {
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
    });
    await userEvent.click(await screen.findByRole("button", { name: "Sign out" }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/login"));
    expect(api.logout).toHaveBeenCalledTimes(1);
    expect(app.queryClient.getQueryData(["session"])).toBeUndefined();
  });

  it("menu toggle flips aria-expanded", async () => {
    mount("/search");
    const toggle = await screen.findByRole("button", { name: "Menu" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
  });

  it("guard: 401 redirects to /login with next", async () => {
    api.getSession.mockRejectedValue(new UnauthorizedError(null));
    const app = mount("/settings");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/login"));
    expect(app.router.state.location.href).toBe("/login?next=%2Fsettings");
  });

  it("unknown path renders NotFoundView", async () => {
    mount("/nowhere");
    expect(await screen.findByRole("heading", { name: "Page not found" })).toBeInTheDocument();
  });
});
