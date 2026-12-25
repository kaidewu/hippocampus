import { QueryClientProvider } from "@tanstack/react-query";
import { act, createEvent, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { nodeQueryOptions } from "../api/nodes";
import { createQueryClient, forgottenQueryOptions } from "../queryClient";
import type { NodeDetail } from "../types/api";
import { LinkPreview } from "./LinkPreview";
import { ReferenceContext, type Interest } from "./ReferenceLink";

const api = vi.hoisted(() => ({ apiFetch: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));

const node = (over: Partial<NodeDetail> = {}): NodeDetail => ({
  handle: "n:bea777", name: "Bea Stone", node_type: "Place", summary: "Invented neighbour", aliases: [], links: [],
  redirected_from: null, ...over,
});

const anchor = document.body.appendChild(document.createElement("a"));
const bea: Interest = { id: "l1", handle: "n:bea777", name: "Bea", type: "Person", anchor };
const ced: Interest = { id: "l2", handle: "n:ced888", name: "Ced", type: "Person", anchor };
const show = vi.fn();
const hide = vi.fn();

function mount(interest = bea, client = createQueryClient(() => {})) {
  const ui = (next: Interest) => (
    <QueryClientProvider client={client}>
      <ReferenceContext.Provider value={{ article: "abc123", active: next.handle, shownId: next.id, previewId: "card", show, hide }}>
        <LinkPreview key={next.id} interest={next} />
      </ReferenceContext.Provider>
    </QueryClientProvider>
  );
  const view = render(ui(interest));
  return { client, switchTo: (next: Interest) => view.rerender(ui(next)) };
}

const card = () => screen.queryByRole("tooltip", { hidden: true });

function deferred() {
  let resolve!: (value: NodeDetail) => void;
  const promise = new Promise<NodeDetail>((r) => (resolve = r));
  return { promise, resolve };
}

beforeEach(() => {
  vi.resetAllMocks();
  api.apiFetch.mockResolvedValue(node());
});

describe("LinkPreview", () => {
  it("shows the known name and type while loading, then the record", async () => {
    const answer = deferred();
    api.apiFetch.mockReturnValue(answer.promise);
    mount();
    expect(card()).toHaveTextContent("BeaPersonLoading summary…");
    expect(card()).toHaveAttribute("id", "card");
    expect(card()).toHaveAttribute("popover", "manual");
    await act(async () => answer.resolve(node()));
    await waitFor(() => expect(card()).toHaveTextContent("Bea StonePlaceInvented neighbour"));
    expect(api.apiFetch.mock.calls).toEqual([["/api/nodes/bea777"]]);
  });

  it("says when there is no summary", async () => {
    api.apiFetch.mockResolvedValue(node({ summary: "  " }));
    mount();
    expect(await screen.findByText("No summary yet.")).toBeInTheDocument();
  });

  it("renders markup as text and cuts long summaries at 280", async () => {
    api.apiFetch.mockResolvedValue(node({ summary: `<b>x</b> ${"a".repeat(400)}` }));
    mount();
    const summary = await screen.findByText(/<b>x<\/b>/);
    expect(summary.querySelector("b")).toBeNull();
    expect(summary.textContent).toBe(`<b>x</b> ${"a".repeat(271)}…`);
  });

  it.each([404, 400, 409])("hides the name on %i", async (status) => {
    api.apiFetch.mockRejectedValue(new ApiError(status, null));
    mount();
    expect(await screen.findByText("This page is not available.")).toBeInTheDocument();
    expect(card()?.textContent).toBe("This page is not available.");
  });

  it("renders nothing on 410 and records the removal", async () => {
    api.apiFetch.mockRejectedValue(new ApiError(410, null));
    const { client } = mount();
    await waitFor(() => expect(card()).toBeNull());
    expect(client.getQueryData(forgottenQueryOptions.queryKey)).toEqual(["bea777"]);
  });

  it.each([new ApiError(500, null), new TypeError("offline")])("keeps the known name on %s, without retrying", async (error) => {
    api.apiFetch.mockRejectedValue(error);
    mount();
    expect(await screen.findByText("Preview unavailable. The link still works.")).toBeInTheDocument();
    expect(card()).toHaveTextContent("BeaPerson");
    expect(api.apiFetch).toHaveBeenCalledTimes(1);
  });

  it("does not show old data beside a failed refetch", async () => {
    const client = createQueryClient(() => {});
    client.setQueryData(nodeQueryOptions("bea777").queryKey, node(), { updatedAt: 1 });
    api.apiFetch.mockRejectedValue(new ApiError(500, null));
    mount(bea, client);
    expect(card()).toHaveTextContent("Invented neighbour");
    expect(await screen.findByText("Preview unavailable. The link still works.")).toBeInTheDocument();
    expect(card()).not.toHaveTextContent("Bea Stone");
    expect(card()).not.toHaveTextContent("Invented neighbour");
  });

  it("never lets a late answer replace the newer card", async () => {
    const [a, b] = [deferred(), deferred()];
    api.apiFetch.mockImplementation((path: string) => (path.endsWith("bea777") ? a.promise : b.promise));
    const { switchTo } = mount();
    switchTo(ced);
    await act(async () => b.resolve(node({ handle: "n:ced888", name: "Ced Reed", summary: "Second" })));
    await waitFor(() => expect(card()).toHaveTextContent("Ced Reed"));
    await act(async () => a.resolve(node()));
    expect(card()).toHaveTextContent("Ced Reed");
    expect(card()).not.toHaveTextContent("Bea Stone");
  });

  it("shows nothing of the previous record while the next one loads", async () => {
    const client = createQueryClient(() => {});
    const ui = (next: Interest) => (
      <QueryClientProvider client={client}>
        <LinkPreview interest={next} />
      </QueryClientProvider>
    );
    const view = render(ui(bea));
    expect(await screen.findByText("Bea Stone")).toBeInTheDocument();
    api.apiFetch.mockReturnValue(deferred().promise);
    view.rerender(ui(ced));
    expect(card()).toHaveTextContent("CedPersonLoading summary…");
    expect(card()).not.toHaveTextContent("Bea Stone");
  });

  it("refreshes the open article once when the target was merged", async () => {
    api.apiFetch.mockResolvedValue(node({ handle: "n:dv0999", name: "Dov", redirected_from: "n:bea777" }));
    const client = createQueryClient(() => {});
    const invalidate = vi.spyOn(client, "invalidateQueries");
    mount(bea, client);
    expect(await screen.findByText("Dov")).toBeInTheDocument();
    expect(invalidate.mock.calls).toEqual([[{ queryKey: ["node", "abc123"], exact: true }]]);
  });

  it("holds while the mouse is on it and dismisses when the link leaves the viewport", async () => {
    mount();
    const pointer = (kind: "pointerOver" | "pointerOut", pointerType: string) => {
      const event = createEvent[kind](card()!);
      Object.defineProperty(event, "pointerType", { value: pointerType });
      fireEvent(card()!, event);
    };
    pointer("pointerOver", "touch");
    expect(show).not.toHaveBeenCalled();
    pointer("pointerOver", "mouse");
    expect(show).toHaveBeenCalledWith(bea);
    pointer("pointerOut", "mouse");
    expect(hide).toHaveBeenCalledWith("l1", true);
    hide.mockClear();
    fireEvent.scroll(window);
    expect(hide).not.toHaveBeenCalled();
    vi.spyOn(anchor, "getBoundingClientRect").mockReturnValue(new DOMRect(0, -100, 40, 20));
    fireEvent.scroll(window);
    expect(hide).toHaveBeenCalledWith("l1");
  });
});
