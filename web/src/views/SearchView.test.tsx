import { QueryClientProvider, keepPreviousData, queryOptions, skipToken } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { SearchParams, SearchResponse } from "../types/api";

const api = vi.hoisted(() => ({ searchMemory: vi.fn(), getSearchFacets: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/search", () => {
  return {
    searchMemory: api.searchMemory,
    getSearchFacets: api.getSearchFacets,
    searchQueryOptions: (params: SearchParams) =>
      queryOptions({
        queryKey: ["search", params] as const,
        queryFn: params.q ? () => api.searchMemory(params) as Promise<SearchResponse> : skipToken,
        placeholderData: keepPreviousData,
      }),
    facetsQueryOptions: () => queryOptions({ queryKey: ["search-facets"] as const, queryFn: () => api.getSearchFacets() }),
  };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const response = (over: Partial<SearchResponse> = {}): SearchResponse => ({
  nodes: [{ handle: "n:7kq2m9", name: "Marta Vega", node_type: "Person", aliases: ["Mar"], summary: "Potter and friend." }],
  docs: [{ handle: "d:x4b8tq", date: "2026-09-14", kind: "journal", author: "user", client: "notes-app", lang: "es", node_names: ["Marta Vega"], excerpt: "Hoy el horno estaba frio." }],
  beyond_caps: 0, semantic: "on", ...over,
});

function mount(path: string) {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.getSearchFacets.mockResolvedValue({ clients: ["notes-app"], langs: ["es", "en"] });
  api.searchMemory.mockResolvedValue(response());
});

describe("SearchView", () => {
  it("idle: prompt only, no request, no live region", async () => {
    mount("/search");
    expect(await screen.findByText(/Search people, places/)).toBeInTheDocument();
    expect(api.searchMemory).not.toHaveBeenCalled();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("loading", async () => {
    api.searchMemory.mockReturnValue(new Promise(() => {}));
    mount("/search?q=kiln");
    const region = await screen.findByRole("status", { name: "Loading results" });
    expect(region).toHaveAttribute("aria-busy", "true");
  });

  it("empty with and without filters", async () => {
    api.searchMemory.mockResolvedValue(response({ nodes: [], docs: [] }));
    mount("/search?q=kiln&type=Place");
    expect(await screen.findByText(/Nothing matches “kiln” with these filters/)).toBeInTheDocument();
    const action = screen.getAllByRole("button", { name: "Clear filters" });
    await userEvent.click(action[action.length - 1]!);
    expect(await screen.findByText(/Try a name, a place/)).toBeInTheDocument();
  });

  it("error retries", async () => {
    api.searchMemory.mockRejectedValue(new ApiError(429, null));
    mount("/search?q=kiln");
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load results.");
    api.searchMemory.mockResolvedValue(response());
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: "Marta Vega" })).toBeInTheDocument();
    expect(api.searchMemory.mock.calls.length).toBeGreaterThanOrEqual(2);
  });

  it("full", async () => {
    api.searchMemory.mockResolvedValue(response({ beyond_caps: 7, semantic: "pending" }));
    mount("/search?q=horno");
    const link = await screen.findByRole("link", { name: "Marta Vega" });
    expect(link).toHaveAttribute("href", "/nodes/7kq2m9");
    const entity = link.closest("li")!;
    expect(within(entity).getByText("Person")).toBeInTheDocument();
    expect(within(entity).getByText("n:7kq2m9")).toBeInTheDocument();
    expect(within(entity).getByText("Potter and friend.")).toBeInTheDocument();
    const doc = screen.getByRole("link", { name: "2026-09-14 Journal" });
    expect(doc).toHaveAttribute("href", "/docs/x4b8tq");
    const row = doc.closest("li")!;
    expect(within(row).getByText("Spanish")).toBeInTheDocument();
    expect(within(row).getByText("You")).toBeInTheDocument();
    expect(within(row).getByText("notes-app")).toBeInTheDocument();
    expect(within(row).getByText("Hoy el horno estaba frio.")).toHaveAttribute("lang", "es");
    expect(within(row).getByText("Marta Vega")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("1 entity and 1 document. Meaning search is still indexing");
    expect(screen.getByText(/7 more matches not shown/)).toBeInTheDocument();
  });

  it("submit pushes the URL and queries with filters", async () => {
    const app = mount("/search?q=horno&type=Person");
    await screen.findByRole("link", { name: "Marta Vega" });
    const input = screen.getByLabelText("Search your memory");
    await userEvent.clear(input);
    await userEvent.type(input, "kiln{Enter}");
    await waitFor(() => expect(app.router.state.location.href).toBe("/search?q=kiln&type=Person"));
    await waitFor(() => expect(api.searchMemory).toHaveBeenLastCalledWith({ q: "kiln", type: "Person" }));
  });

  it("restores state from the URL and replaces on filter change", async () => {
    const app = mount("/search?q=horno&type=Person&from=2026-01-01&to=2026-02-01&lang=es&author=user&client=notes-app");
    await screen.findByRole("link", { name: "Marta Vega" });
    expect(screen.getByLabelText("Search your memory")).toHaveValue("horno");
    expect(screen.getByLabelText("Type")).toHaveValue("Person");
    expect(screen.getByLabelText("From")).toHaveValue("2026-01-01");
    expect(screen.getByLabelText("To")).toHaveValue("2026-02-01");
    await waitFor(() => expect(screen.getByLabelText("Language")).toHaveValue("es"));
    expect(screen.getByLabelText("Written by")).toHaveValue("user");
    expect(screen.getByLabelText("Client")).toHaveValue("notes-app");
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Place");
    await waitFor(() => expect(app.router.state.location.search).toMatchObject({ q: "horno", type: "Place" }));
    await waitFor(() => expect(api.searchMemory).toHaveBeenLastCalledWith(expect.objectContaining({ type: "Place" })));
  });
});
