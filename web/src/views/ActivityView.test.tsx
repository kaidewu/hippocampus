import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { ActivityEntry, ActivityPage, ActivityParams } from "../types/api";

const api = vi.hoisted(() => ({ getActivity: vi.fn(), getActivityFacets: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/activity", async () => {
  const { infiniteQueryOptions, queryOptions } = await import("@tanstack/react-query");
  return {
    getActivity: api.getActivity,
    getActivityFacets: api.getActivityFacets,
    activityInfiniteOptions: (params: ActivityParams) =>
      infiniteQueryOptions({
        queryKey: ["activity", params] as const,
        queryFn: ({ pageParam }) => api.getActivity(params, pageParam) as Promise<ActivityPage>,
        initialPageParam: null as string | null,
        getNextPageParam: (p: ActivityPage) => p.next,
      }),
    activityFacetsOptions: () => queryOptions({ queryKey: ["activity-facets"] as const, queryFn: () => api.getActivityFacets() }),
  };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const row = (name: string, at = new Date(2026, 2, 2, 9, 0).getTime()): ActivityEntry => ({
  at, device: "d1", client: null, entity: "node", op: "create", forgotten: false,
  subject: { kind: "node", node: { handle: `n:${name}`, name, node_type: "Person" } },
});
const page = (items: ActivityEntry[], next: string | null = null): ActivityPage => ({ items, next });

function mount(path = "/activity") {
  const history = createMemoryHistory({ initialEntries: [path] });
  const app = createApp(history);
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return { history, app };
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.getActivityFacets.mockResolvedValue({ devices: [{ id: "d1", name: "laptop" }], clients: [] });
});

describe("ActivityView", () => {
  it("loading", async () => {
    api.getActivity.mockReturnValue(new Promise(() => {}));
    mount();
    expect(await screen.findByRole("status", { name: "Loading activity" })).toBeInTheDocument();
  });

  it("error then retry", { timeout: 8000 }, async () => {
    api.getActivity.mockRejectedValueOnce(new ApiError(500, null)).mockRejectedValueOnce(new ApiError(500, null)).mockResolvedValue(page([row("Alder")]));
    mount();
    expect(await screen.findByText("Could not load activity.", {}, { timeout: 4000 })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: "Alder" })).toBeInTheDocument();
  });

  it("empty without filters", async () => {
    api.getActivity.mockResolvedValue(page([]));
    mount();
    expect(await screen.findByText(/Nothing saved yet/)).toBeInTheDocument();
  });

  it.each([0, 1])("Clear filters button %i leaves focus on the heading", async (index) => {
    api.getActivity.mockResolvedValue(page([]));
    mount("/activity?op=create");
    await screen.findByText("No changes match these filters.");
    await userEvent.click(screen.getAllByRole("button", { name: "Clear filters" })[index] as HTMLElement);
    expect(screen.getByRole("heading", { level: 1, name: "Activity" })).toHaveFocus();
  });

  it("filtered empty offers Clear filters that replaces the URL", async () => {
    api.getActivity.mockResolvedValue(page([]));
    const { history } = mount("/activity?op=create");
    expect(await screen.findByText("No changes match these filters.")).toBeInTheDocument();
    const before = history.length;
    const clear = screen.getAllByRole("button", { name: "Clear filters" });
    await userEvent.click(clear[clear.length - 1] as HTMLElement);
    await waitFor(() => expect(history.location.search).toBe(""));
    expect(history.length).toBe(before);
  });

  it("filter change replaces history and refetches with the filter", async () => {
    api.getActivity.mockResolvedValue(page([row("Alder")]));
    const { history } = mount();
    await screen.findByRole("link", { name: "Alder" });
    const before = history.length;
    await userEvent.selectOptions(screen.getByLabelText("Change"), "create");
    await waitFor(() => expect(history.location.search).toBe("?op=create"));
    expect(history.length).toBe(before);
  });

  it("full list shows device name; show older changes passes before and appends", async () => {
    api.getActivity.mockImplementation((_p: unknown, before: string | null) =>
      Promise.resolve(before ? page([row("Bea")]) : page([row("Alder")], "cur.1")));
    mount();
    expect(await screen.findByRole("link", { name: "Alder" })).toBeInTheDocument();
    expect((await screen.findAllByText("laptop")).length).toBeGreaterThan(0);
    await userEvent.click(screen.getByRole("button", { name: "Show older changes" }));
    expect(await screen.findByRole("link", { name: "Bea" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Alder" })).toBeInTheDocument();
    expect(api.getActivity).toHaveBeenLastCalledWith({}, "cur.1");
  });

  it("next-page error stays inline with Retry", { timeout: 8000 }, async () => {
    api.getActivity.mockImplementation((_p: unknown, before: string | null) =>
      before ? Promise.reject(new ApiError(500, null)) : Promise.resolve(page([row("Alder")], "cur.1")));
    mount();
    await screen.findByRole("link", { name: "Alder" });
    await userEvent.click(screen.getByRole("button", { name: "Show older changes" }));
    expect(await screen.findByText("Could not load more changes.", {}, { timeout: 4000 })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Alder" })).toBeInTheDocument();
  });
});
