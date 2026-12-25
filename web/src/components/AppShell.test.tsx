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
  it("shows Explore nav, marks the active link and has no Menu toggle", async () => {
    mount("/library");
    const nav = await screen.findByRole("navigation", { name: "Explore" });
    expect(within(nav).getByRole("link", { name: "Index" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Graph" })).not.toHaveAttribute("aria-current");
    expect(within(nav).getByRole("button", { name: "More" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Settings" })).toHaveAttribute("href", "/settings");
    expect(screen.queryByRole("button", { name: "Menu" })).toBeNull();
  });

  it("More holds Living Persona, Conversations and Activity before Sign out", async () => {
    mount("/library");
    const nav = await screen.findByRole("navigation", { name: "Explore" });
    const items = within(nav).getAllByRole("link", { hidden: true }).map((l) => l.textContent);
    expect(items).toEqual(["Index", "Graph", "Living Persona", "Personal Dictionary", "Memory Timeline", "Conversations", "Activity"]);
    const last = within(nav).getAllByRole("button", { hidden: true }).at(-1);
    expect(last).toHaveTextContent("Sign out");
  });

  it("home shows the wordmark heading and a search field", async () => {
    const app = mount("/");
    expect(await screen.findByRole("heading", { level: 1, name: /Hippocampus/ })).toBeInTheDocument();
    expect(screen.getByRole("search")).toBeInTheDocument();
    expect(app.router.state.location.pathname).toBe("/");
  });

  it("Sign out calls logout, clears the cache and lands on /login", async () => {
    const app = mount("/library");
    api.logout.mockImplementation(async () => {
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
    });
    await userEvent.click(await screen.findByRole("button", { name: "Sign out", hidden: true }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/login"));
    expect(api.logout).toHaveBeenCalledTimes(1);
    expect(app.queryClient.getQueryData(["session"])).toBeUndefined();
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
