import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode, act } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createQueryClient } from "../queryClient";
import type { RelationDetail, Relationship, RelationSource } from "../types/api";
import { SourceInspector } from "./SourceInspector";

const api = vi.hoisted(() => ({ apiFetch: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));

const page = (handle: string, name: string) => ({ handle, name, node_type: "Person" as const });
const A: Relationship = { from: page("n:abc123", "Alder"), edge_type: "friend_of", to: page("n:bea777", "Bea") };
const B: Relationship = { from: page("n:bea777", "Bea"), edge_type: "works_with", to: page("n:abc123", "Alder") };

const recorded: RelationSource = {
  state: "recorded", handle: "d:q7m2ka", kind: "journal", lang: "es", author: "user", client: "notes-app",
  occurred_at: "2026-03", saved_at: Date.UTC(2026, 3, 2, 12), excerpt: "La linterna\nseguía encendida.", truncated: true,
};
const detail = (r: Relationship, over: Partial<RelationDetail> = {}): RelationDetail =>
  ({ ...r, note: "Invented note", recorded_at: Date.UTC(2026, 3, 2, 12), source: recorded, ...over });

/** React Query notifies on a timer. */
const settle = (act_: () => void) => act(async () => {
  act_();
  await new Promise((r) => setTimeout(r, 5));
});

function held() {
  let resolve!: (v: RelationDetail) => void;
  let reject!: (e: Error) => void;
  const promise = new Promise<RelationDetail>((a, b) => [resolve, reject] = [a, b]);
  return { promise, resolve, reject };
}

async function mount(relationships: Relationship[]) {
  const client = createQueryClient(() => {});
  client.setDefaultOptions({ queries: { retry: false } });
  const onClose = vi.fn();
  const root = createRootRoute({
    component: () => (
      <StrictMode>
        <button type="button">Outside</button>
        <SourceInspector relationships={relationships} onClose={onClose} fallback={() => null} />
      </StrictMode>
    ),
  });
  const docs = createRoute({ getParentRoute: () => root, path: "/docs/$key" });
  const index = createRoute({ getParentRoute: () => root, path: "/" });
  const router = createRouter({ routeTree: root.addChildren([docs, index]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  await router.load();
  const view = render(<QueryClientProvider client={client}><RouterProvider router={router} /></QueryClientProvider>);
  await screen.findByRole("dialog", { name: "Source of this relationship" });
  return { client, onClose, view };
}

const heading = () => screen.getByRole("heading", { name: "Source of this relationship" });
const status = () => screen.getAllByRole("status").find((s) => !s.classList.contains("skeleton"))!;
const excerpt = () => document.querySelector("blockquote");

beforeEach(() => {
  api.apiFetch.mockReset();
});

describe("SourceInspector", () => {
  it("offers to hide the wiki from inside the dialog, before Close", async () => {
    api.apiFetch.mockReturnValue(held().promise);
    await mount([A]);
    const names = within(screen.getByRole("dialog")).getAllByRole("button").map((b) => b.getAttribute("aria-label") ?? b.textContent);
    expect(names.slice(0, 2)).toEqual(["Hide the wiki", "Close"]);
  });

  it("shows the selection while loading, then the recorded source", async () => {
    const answer = held();
    api.apiFetch.mockReturnValue(answer.promise);
    const { onClose } = await mount([A]);
    expect(onClose).not.toHaveBeenCalled();
    expect(heading()).toHaveFocus();
    expect(screen.getByText("Alder friend of Bea.")).toBeInTheDocument();
    expect(screen.getByRole("status", { name: "Loading the recorded source" })).toBeInTheDocument();
    await settle(() => answer.resolve(detail(A)));
    expect(excerpt()).toHaveTextContent("La linterna seguía encendida.");
    expect(excerpt()).toHaveAttribute("lang", "es");
    expect(excerpt()?.textContent).toBe("La linterna\nseguía encendida.");
    for (const text of ["In my words", "Invented note", "Start of the document. It continues in the original.", "Journal", "Spanish", "Dated 2026-03", "Saved from notes-app", "d:q7m2ka", /note may have changed/])
      expect(screen.getByText(text)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open the original document" })).toHaveAttribute("href", "/docs/q7m2ka");
    expect(status()).toHaveTextContent("Recorded source loaded.");
  });

  it("names an agent, a missing date and a blank excerpt", async () => {
    api.apiFetch.mockResolvedValue(detail(A, { note: null, source: { ...recorded, author: "agent", lang: "und", occurred_at: null, excerpt: " \n", truncated: false } }));
    await mount([A]);
    for (const text of ["Written by an agent", "No date recorded", "No note recorded.", "No excerpt available.", "Start of the document."])
      expect(await screen.findByText(text)).toBeInTheDocument();
    expect(screen.queryByText(/note may have changed/)).toBeNull();
    expect(excerpt()).toBeNull();
  });

  it.each([
    ["none", "No source document was recorded for this relationship."],
    ["forgotten", "The source of this relationship was forgotten. Its text is no longer stored."],
  ] as const)("says when the source is %s", async (state, copy) => {
    api.apiFetch.mockResolvedValue(detail(A, { source: { state } }));
    await mount([A]);
    await waitFor(() => expect(status()).toHaveTextContent(copy));
    expect(excerpt()).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it.each([
    [404, "This relationship is no longer stored."],
    [409, "This relationship could not be identified. Close this and open it again."],
    [410, "One of these pages was forgotten, and this relationship with it."],
  ])("drops names and note on %i and does not ask again", async (code, copy) => {
    api.apiFetch.mockRejectedValue(new ApiError(code, null));
    const { client } = await mount([A]);
    await waitFor(() => expect(status()).toHaveTextContent(copy));
    expect(screen.queryByText(/Alder/)).toBeNull();
    const calls = api.apiFetch.mock.calls.length;
    await act(async () => {
      window.dispatchEvent(new Event("visibilitychange"));
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(api.apiFetch.mock.calls.length).toBe(calls);
    const invalidate = vi.spyOn(client, "invalidateQueries");
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(invalidate.mock.calls.map(([f]) => f?.queryKey)).toEqual([["graph"], ["node"]]);
  });

  it("retries another failure and keeps focus in the dialog", async () => {
    api.apiFetch.mockRejectedValueOnce(new ApiError(500, null)).mockResolvedValue(detail(A));
    const { onClose } = await mount([A]);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load the recorded source.");
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(heading()).toHaveFocus();
    await waitFor(() => expect(excerpt()).not.toBeNull());
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("hides the excerpt during a refetch and after it fails", async () => {
    api.apiFetch.mockResolvedValue(detail(A));
    const { client } = await mount([A]);
    await waitFor(() => expect(excerpt()).not.toBeNull());
    const again = held();
    api.apiFetch.mockReturnValue(again.promise);
    act(() => void client.refetchQueries({ queryKey: ["relation"] }));
    await waitFor(() => expect(excerpt()).toBeNull());
    expect(screen.queryByText("Invented note")).toBeNull();
    await settle(() => again.reject(new ApiError(500, null)));
    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(excerpt()).toBeNull();
    expect(screen.queryByText("Invented note")).toBeNull();
  });

  it("returns focus to the heading when a refetch removes the focused link", async () => {
    api.apiFetch.mockResolvedValue(detail(A));
    const { client } = await mount([A]);
    (await screen.findByRole("link", { name: "Open the original document" })).focus();
    api.apiFetch.mockReturnValue(held().promise);
    act(() => void client.refetchQueries({ queryKey: ["relation"] }));
    await waitFor(() => expect(heading()).toHaveFocus());
  });

  it("asks nothing until one relationship is chosen and ignores a late answer", async () => {
    const [first, second] = [held(), held()];
    api.apiFetch.mockImplementation((path: string) => (path.includes("friend_of") ? first.promise : second.promise));
    await mount([A, B]);
    expect(screen.getByText("This line holds 2 relationships. Choose one.")).toBeInTheDocument();
    expect(api.apiFetch).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Alder friend of Bea" }));
    expect(heading()).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: "Choose another relationship" }));
    expect(screen.getByRole("button", { name: "Alder friend of Bea" })).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: "Bea works with Alder" }));
    await settle(() => first.resolve(detail(A, { note: "Note of A" })));
    expect(screen.queryByText("Note of A")).toBeNull();
    expect(excerpt()).toBeNull();
    await settle(() => second.resolve(detail(B, { note: "Note of B" })));
    expect(screen.getByText("Note of B")).toBeInTheDocument();
  });

  it("keeps no source once it is gone from the screen", async () => {
    api.apiFetch.mockResolvedValue(detail(A));
    const { client, view } = await mount([A]);
    await waitFor(() => expect(excerpt()).not.toBeNull());
    view.unmount();
    await waitFor(() => expect(client.getQueryCache().findAll({ queryKey: ["relation"] })).toEqual([]), { timeout: 200 });
  });

  it("shows the names the answer gives after a merge", async () => {
    api.apiFetch.mockResolvedValue(detail(A, { from: page("n:ced888", "Ced") }));
    await mount([A]);
    expect(await screen.findByText("Ced friend of Bea.")).toBeInTheDocument();
  });
});
