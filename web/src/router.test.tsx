import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { UnauthorizedError } from "./api/client";
import { createApp } from "./router";

const api = vi.hoisted(() => ({ getSession: vi.fn(), login: vi.fn(), logout: vi.fn() }));
vi.mock("./api/session", () => api);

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
});

describe("router", () => {
  it("keeps numeric-looking search values as strings", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    const app = mount("/search?q=2024&type=Person&from=2026-01-01");
    await screen.findByRole("heading", { name: "Search" });
    expect(app.router.state.location.search).toEqual({ q: "2024", type: "Person", from: "2026-01-01" });
    vi.unstubAllGlobals();
  });

  it("serializes navigation without JSON quoting", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    const app = mount("/search?q=kiln");
    await screen.findByRole("heading", { name: "Search" });
    await app.router.navigate({ to: "/search", search: { q: "2024" } });
    expect(app.router.state.location.href).toBe("/search?q=2024");
    vi.unstubAllGlobals();
  });

  it("redirects blank /search to home without requests", async () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    const app = mount("/search?q=%20");
    await screen.findByRole("heading", { level: 1, name: /Hippocampus/ });
    expect(app.router.state.location.pathname).toBe("/");
    expect(fetchMock).not.toHaveBeenCalled();
    vi.unstubAllGlobals();
  });

  it("renders the node view", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    mount("/nodes/7kq2m9");
    expect(await screen.findByRole("status", { name: "Loading entity" })).toBeInTheDocument();
    vi.unstubAllGlobals();
  });

  it("renders the document view", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    mount("/docs/x4b8tq");
    expect(await screen.findByRole("status", { name: "Loading document" })).toBeInTheDocument();
    vi.unstubAllGlobals();
  });

  it("normalizes graph search params", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    const app = mount("/graph?hide=Theme,bogus,Self&self=show&x=1");
    await screen.findByRole("status", { name: "Loading graph" });
    expect(app.router.state.matches.at(-1)?.search).toMatchObject({ hide: "Theme", self: "show" });
    vi.unstubAllGlobals();
  });

  it("normalizes activity search params", async () => {
    const fetchMock = vi.fn(() => new Promise<Response>(() => {}));
    vi.stubGlobal("fetch", fetchMock);
    mount("/activity?entity=bogus&op=create&x=1");
    await screen.findByRole("status", { name: "Loading activity" });
    expect(fetchMock).toHaveBeenCalledWith("/api/activity?op=create", expect.anything());
    vi.unstubAllGlobals();
  });

  it("keeps view=alternate on documents and drops other values", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    const app = mount("/docs/x4b8tq?view=alternate");
    await screen.findByRole("status", { name: "Loading document" });
    expect(app.router.state.matches.at(-1)?.search).toEqual({ view: "alternate" });
    vi.unstubAllGlobals();
  });

  it("validates the document view search", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    const app = mount("/docs/x4b8tq");
    await screen.findByRole("status", { name: "Loading document" });
    const validate = app.router.routesById["/_app/docs/$key"]?.options.validateSearch as (raw: Record<string, unknown>) => unknown;
    expect(validate({ view: "bogus" })).toEqual({});
    expect(validate({ view: "alternate" })).toEqual({ view: "alternate" });
    vi.unstubAllGlobals();
  });

  it("keeps library params as strings", async () => {
    const app = mount("/library?view=documents&kind=journal&after=c");
    await screen.findByRole("heading", { name: "Index" });
    expect(app.router.state.location.search).toEqual({ view: "documents", kind: "journal", after: "c" });
  });

  it("resolves a conversation id", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    mount("/conversations/0190f3a2-0000-7000-8000-000000000001");
    expect(await screen.findByRole("status", { name: "Loading conversation" })).toBeInTheDocument();
    vi.unstubAllGlobals();
  });

  it("redirects unauthenticated conversation visits to login with next", async () => {
    api.getSession.mockRejectedValue(new UnauthorizedError(null));
    const app = mount("/conversations/0190f3a2-0000-7000-8000-000000000001");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/login"));
    expect(app.router.state.location.href).toBe(
      "/login?next=%2Fconversations%2F0190f3a2-0000-7000-8000-000000000001",
    );
  });

  it("redirects unauthenticated detail visits to login with next", async () => {
    api.getSession.mockRejectedValue(new UnauthorizedError(null));
    const app = mount("/nodes/7kq2m9");
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/login"));
    expect(app.router.state.location.href).toBe("/login?next=%2Fnodes%2F7kq2m9");
  });

  it("renders the settings view without placeholder copy", async () => {
    vi.stubGlobal("fetch", () => new Promise(() => {}));
    mount("/settings");
    expect(await screen.findByRole("heading", { name: "Settings" })).toBeInTheDocument();
    expect(await screen.findByRole("status", { name: "Loading devices" })).toBeInTheDocument();
    expect(screen.queryByText("This screen is not available yet.")).toBeNull();
    vi.unstubAllGlobals();
  });
});
