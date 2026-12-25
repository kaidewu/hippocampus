import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "../api/client";
import { trailEpoch } from "../lib/trail";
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

async function submit(password = "invented-pass") {
  await userEvent.type(await screen.findByLabelText("Admin password"), password);
  await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockRejectedValue(new UnauthorizedError(null));
});

describe("LoginView", () => {
  it("success navigates to the safe next", async () => {
    api.login.mockResolvedValue({ expires_in_secs: 1 });
    api.getSession.mockRejectedValueOnce(new UnauthorizedError(null)).mockResolvedValue({ expires_in_secs: 1 });
    const app = mount("/login?next=%2Flibrary");
    await submit();
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/library"));
    expect(api.login).toHaveBeenCalledWith({ password: "invented-pass" });
  });

  it("login without next lands on home", async () => {
    api.login.mockResolvedValue({ expires_in_secs: 1 });
    api.getSession.mockRejectedValueOnce(new UnauthorizedError(null)).mockResolvedValue({ expires_in_secs: 1 });
    const app = mount("/login");
    await submit();
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/"));
  });

  it("401 shows Wrong password in an alert linked by aria-describedby", async () => {
    api.login.mockRejectedValue(new UnauthorizedError(null));
    mount("/login");
    await submit();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Wrong password.");
    expect(screen.getByLabelText("Admin password")).toHaveAttribute("aria-describedby", alert.id);
  });

  it("429 shows the seconds", async () => {
    api.login.mockRejectedValue(new ApiError(429, { error: "locked", retry_after_secs: 42 }));
    mount("/login");
    await submit();
    expect(await screen.findByRole("alert")).toHaveTextContent("Try again in 42 s.");
  });

  it("button is disabled while pending", async () => {
    api.login.mockReturnValue(new Promise(() => {}));
    mount("/login");
    await submit();
    expect(await screen.findByRole("button", { name: "Signing in…" })).toBeDisabled();
  });

  it("already signed in bounces to next", async () => {
    api.getSession.mockResolvedValue({ expires_in_secs: 1 });
    const app = mount("/login?next=%2Fgraph");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/graph"));
  });

  it("a successful login rotates the trail epoch", async () => {
    api.login.mockResolvedValue({ expires_in_secs: 1 });
    api.getSession.mockRejectedValueOnce(new UnauthorizedError(null)).mockResolvedValue({ expires_in_secs: 1 });
    const before = trailEpoch();
    const app = mount("/login");
    await submit();
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/"));
    expect(trailEpoch()).not.toBe(before);
  });

  it("a failed login keeps the trail epoch", async () => {
    api.login.mockRejectedValue(new UnauthorizedError(null));
    const before = trailEpoch();
    mount("/login");
    await submit();
    await screen.findByText("Wrong password.");
    expect(trailEpoch()).toBe(before);
  });

  it("the signed-in redirect keeps the trail epoch", async () => {
    api.getSession.mockResolvedValue({ expires_in_secs: 1 });
    const before = trailEpoch();
    const app = mount("/login?next=%2Fgraph");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/graph"));
    expect(trailEpoch()).toBe(before);
  });

  it("next=//evil falls back to /", async () => {
    api.getSession.mockResolvedValue({ expires_in_secs: 1 });
    const app = mount("/login?next=%2F%2Fevil.test");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/"));
  });
});
