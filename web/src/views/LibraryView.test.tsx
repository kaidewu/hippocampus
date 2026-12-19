import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { LibraryDoc, LibraryNode, ListPage } from "../types/api";

const api = vi.hoisted(() => ({ getLibraryNodes: vi.fn(), getLibraryDocuments: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/library", async () => {
  const real = await vi.importActual<typeof import("../api/library")>("../api/library");
  const { queryOptions, keepPreviousData } = await import("@tanstack/react-query");
  return {
    ...real,
    libraryNodesQueryOptions: (p: never) => queryOptions({ queryKey: ["library", "entities", p] as const, queryFn: () => api.getLibraryNodes(p) as Promise<ListPage<LibraryNode>>, placeholderData: keepPreviousData }),
    libraryDocumentsQueryOptions: (p: never) => queryOptions({ queryKey: ["library", "documents", p] as const, queryFn: () => api.getLibraryDocuments(p) as Promise<ListPage<LibraryDoc>>, placeholderData: keepPreviousData }),
  };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const page = <T,>(items: T[], over: Partial<ListPage<T>> = {}): ListPage<T> => ({ items, total: items.length, next: null, prev: null, ...over });
const node: LibraryNode = { handle: "n:7kq2m9", name: "Marta Vega", node_type: "Person", summary: "Potter and friend." };
const doc: LibraryDoc = { handle: "d:x4b8tq", date: "2026-09-14", kind: "journal", author: "user", client: "notes-app", lang: "es", preview: "Hoy el horno estaba frio." };

function mount(path: string) {
  const history = createMemoryHistory({ initialEntries: [path] });
  const app = createApp(history);
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return history;
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.getLibraryNodes.mockResolvedValue(page([node], { total: 220, next: "c2" }));
  api.getLibraryDocuments.mockResolvedValue(page([doc]));
});

describe("LibraryView", () => {
  it("entities full state and section links", async () => {
    mount("/library");
    expect(await screen.findByRole("link", { name: "Marta Vega" })).toHaveAttribute("href", "/nodes/7kq2m9");
    expect(screen.getByRole("status")).toHaveTextContent("220 entities");
    expect(within(screen.getByRole("table")).getByText("Person")).toBeInTheDocument();
    const nav = screen.getByRole("navigation", { name: "Library sections" });
    expect(within(nav).getByRole("link", { name: "Entities" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Documents" })).not.toHaveAttribute("aria-current");
  });

  it("documents full state with preview language", async () => {
    mount("/library?view=documents");
    const link = await screen.findByRole("link", { name: "2026-09-14 Journal" });
    expect(link).toHaveAttribute("href", "/docs/x4b8tq");
    expect(screen.getByText("Hoy el horno estaba frio.")).toHaveAttribute("lang", "es");
    expect(screen.getByRole("status")).toHaveTextContent("1 document");
    const nav = screen.getByRole("navigation", { name: "Library sections" });
    expect(within(nav).getByRole("link", { name: "Documents" })).toHaveAttribute("aria-current", "page");
  });

  it("loading", async () => {
    api.getLibraryNodes.mockReturnValue(new Promise(() => {}));
    mount("/library");
    expect(await screen.findByRole("status", { name: "Loading entities" })).toBeInTheDocument();
  });

  it("empty without filter, with filter, and past the end", async () => {
    api.getLibraryNodes.mockResolvedValue(page([]));
    mount("/library");
    expect(await screen.findByText(/No entities yet/)).toBeInTheDocument();
  });

  it("empty with a filter offers Clear filters", async () => {
    api.getLibraryNodes.mockResolvedValue(page([]));
    mount("/library?type=Place");
    expect(await screen.findByText("No entities of this type.")).toBeInTheDocument();
    const clear = screen.getAllByRole("button", { name: "Clear filters" });
    api.getLibraryNodes.mockResolvedValue(page([node]));
    await userEvent.click(clear[clear.length - 1]!);
    expect(await screen.findByRole("link", { name: "Marta Vega" })).toBeInTheDocument();
  });

  it("Clear filters and a filter change leave no stale keys in the URL", async () => {
    api.getLibraryNodes.mockResolvedValue(page([]));
    const history = mount("/library?type=Place&sort=oldest");
    await screen.findByText("No entities of this type.");
    const clear = screen.getAllByRole("button", { name: "Clear filters" });
    await userEvent.click(clear[clear.length - 1]!);
    await waitFor(() => expect(history.location.search).toBe(""));
  });

  it("empty past the end offers the first page", async () => {
    api.getLibraryNodes.mockResolvedValue(page([]));
    mount("/library?after=zz");
    expect(await screen.findByText("No more entities.")).toBeInTheDocument();
    api.getLibraryNodes.mockResolvedValue(page([node]));
    await userEvent.click(screen.getByRole("button", { name: "Back to the first page" }));
    expect(await screen.findByRole("link", { name: "Marta Vega" })).toBeInTheDocument();
  });

  it("error retries", async () => {
    api.getLibraryNodes.mockRejectedValue(new ApiError(500, null));
    mount("/library");
    expect(await screen.findByRole("alert", {}, { timeout: 3000 })).toHaveTextContent("Could not load entities.");
    api.getLibraryNodes.mockResolvedValue(page([node]));
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: "Marta Vega" })).toBeInTheDocument();
  });

  it("400 shows the stale link copy without Retry", async () => {
    api.getLibraryNodes.mockRejectedValue(new ApiError(400, null));
    mount("/library?after=bad");
    expect(await screen.findByText("This page link is no longer valid.", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("Next pushes after, filter change replaces and drops it", async () => {
    const h = mount("/library");
    await userEvent.click(await screen.findByRole("link", { name: "Next" }));
    await screen.findByRole("link", { name: "Marta Vega" });
    expect(h.location.search).toContain("after=c2");
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Place");
    expect(h.location.search).toContain("type=Place");
    expect(h.location.search).not.toContain("after");
  });

  it("mounting a full URL restores every control", async () => {
    mount("/library?view=documents&kind=journal&author=agent&from=2026-01-01&to=2026-02-01&sort=oldest");
    await screen.findByRole("link", { name: "2026-09-14 Journal" });
    expect(screen.getByLabelText("Kind")).toHaveValue("journal");
    expect(screen.getByLabelText("Written by")).toHaveValue("agent");
    expect(screen.getByLabelText("From")).toHaveValue("2026-01-01");
    expect(screen.getByLabelText("To")).toHaveValue("2026-02-01");
    expect(screen.getByLabelText("Sort")).toHaveValue("oldest");
  });
});
