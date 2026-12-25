import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createApp } from "../router";
import type { NodeDetail, RelationDetail } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
const canvas = vi.hoisted(() => {
  const proxy: object = new Proxy({}, {
    get: (_t, name) => {
      if (typeof name === "symbol" || name === "then") return undefined;
      return (...args: unknown[]) => {
        if (args.length === 0 && name === "zoom") return 1;
        if (args.length === 0 && name === "centerAt") return { x: 0, y: 0 };
        return proxy;
      };
    },
  });
  return { proxy };
});
vi.mock("force-graph", () => ({ default: function ForceGraph() { return canvas.proxy; } }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const person = (handle: string, name: string) => ({ handle, name, node_type: "Person" as const });
const node = (key: string, name: string): NodeDetail => ({
  handle: `n:${key}`, name, node_type: "Person", summary: "Invented neighbour", aliases: [], redirected_from: null,
  links: [
    { dir: "out", edge_type: "friend_of", other_handle: "n:bea777", other_name: "Bea", other_type: "Person", note: null },
    { dir: "in", edge_type: "works_with", other_handle: "n:ced888", other_name: "Ced", other_type: "Person", note: null },
  ],
});
const answer: RelationDetail = {
  from: person("n:abc123", "Alder"), edge_type: "friend_of", to: person("n:bea777", "Bea"),
  note: "Invented note", recorded_at: 0, source: { state: "none" },
};

const asked = () => api.apiFetch.mock.calls.map(([p]) => p as string);
const relationCalls = () => asked().filter((p) => p.startsWith("/api/relation"));

async function mount(path = "/nodes/abc123") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  await screen.findByRole("button", { name: "Source: Alder friend of Bea" });
  return app;
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.apiFetch.mockImplementation((path: string) => {
    if (path.startsWith("/api/relation")) return Promise.resolve(answer);
    if (path.includes("/documents")) return Promise.resolve({ items: [], total: 0, next: null, prev: null });
    if (path.includes("/history")) return Promise.resolve({ items: [], next: null });
    return Promise.resolve(path.includes("abc123") ? node("abc123", "Alder") : node("ddd444", "Dee"));
  });
});

describe("article source inspector", () => {
  it("adds no request until asked, then asks in stored direction", async () => {
    await mount();
    await waitFor(() => expect(asked()).toHaveLength(4));
    expect(relationCalls()).toEqual([]);
    await userEvent.click(screen.getByRole("button", { name: "Source: Alder friend of Bea" }));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
    expect(relationCalls()).toEqual(["/api/relation?type=friend_of&from=abc123&to=bea777"]);
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Source: Ced works with Alder" }));
    expect(relationCalls().at(-1)).toBe("/api/relation?type=works_with&from=ced888&to=abc123");
  });

  it("drops the dialog on another article and does not bring it back", async () => {
    const app = await mount();
    await act(() => app.router.navigate({ to: "/nodes/$key", params: { key: "ddd444" } }));
    await screen.findByRole("heading", { level: 1, name: "Dee" });
    await act(async () => app.router.history.back());
    await userEvent.click(await screen.findByRole("button", { name: "Source: Alder friend of Bea" }));
    await screen.findByRole("dialog");
    await act(async () => app.router.history.forward());
    await screen.findByRole("heading", { level: 1, name: "Dee" });
    expect(screen.queryByRole("dialog")).toBeNull();
    await act(async () => app.router.history.back());
    await screen.findByRole("heading", { level: 1, name: "Alder" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows no earlier excerpt on reopening, before the forgotten answer arrives", async () => {
    const source = { state: "recorded" as const, handle: "d:q7m2ka", kind: "journal" as const, lang: "en", author: "user" as const, client: "cli", occurred_at: null, saved_at: 0, excerpt: "Invented excerpt.", truncated: false };
    const fallback = api.apiFetch.getMockImplementation()!;
    let reply: Promise<RelationDetail> = Promise.resolve({ ...answer, source });
    api.apiFetch.mockImplementation((path: string) => (path.startsWith("/api/relation") ? reply : fallback(path)));
    await mount();
    const open = () => userEvent.click(screen.getByRole("button", { name: "Source: Alder friend of Bea" }));
    await open();
    expect(await screen.findByText("Invented excerpt.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    let arrive!: (v: RelationDetail) => void;
    reply = new Promise((resolve) => (arrive = resolve));
    await open();
    expect(screen.queryByText("Invented excerpt.")).toBeNull();
    await act(async () => arrive({ ...answer, source: { state: "forgotten" } }));
    expect(await screen.findByText(/source of this relationship was forgotten/)).toBeInTheDocument();
    expect(screen.queryByText("Invented excerpt.")).toBeNull();
  });

  it("returns from the original document to the article and its trail", async () => {
    const fallback = api.apiFetch.getMockImplementation()!;
    const source = { state: "recorded" as const, handle: "d:q7m2ka", kind: "journal" as const, lang: "en", author: "user" as const, client: "cli", occurred_at: null, saved_at: 0, excerpt: "Invented excerpt.", truncated: false };
    api.apiFetch.mockImplementation((path: string) => {
      if (path.startsWith("/api/relation")) return Promise.resolve({ ...answer, source });
      if (path.startsWith("/api/docs/")) return new Promise(() => {});
      return fallback(path);
    });
    const app = await mount();
    await userEvent.click(within(document.querySelector<HTMLElement>(".relation-list")!).getByRole("link", { name: "Bea" }));
    await screen.findByRole("heading", { level: 1, name: "Dee" });
    const trail = () => screen.getByRole("navigation", { name: "Memory trail" }).textContent;
    const before = trail();
    expect(before).toContain("Alder");
    await userEvent.click(await screen.findByRole("button", { name: "Source: Dee friend of Bea" }));
    await userEvent.click(await screen.findByRole("link", { name: "Open the original document" }));
    await waitFor(() => expect(app.router.state.location.pathname).toBe("/docs/q7m2ka"));
    await act(async () => app.router.history.back());
    await screen.findByRole("heading", { level: 1, name: "Dee" });
    expect(trail()).toBe(before);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("offers no source in the expanded local map", async () => {
    await mount();
    const buttons = () => screen.getAllByRole("button", { name: /^Source:/ }).length;
    await userEvent.click(screen.getByRole("button", { name: /Expand map/ }));
    expect(buttons()).toBe(2);
    expect(document.querySelector(".local-map-list")?.textContent).not.toContain("Source");
  });
});
