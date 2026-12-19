import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { InfiniteData, UseInfiniteQueryResult } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { MoreRegion } from "./MoreRegion";

interface Page { items: string[]; next: string | null }
type Q = UseInfiniteQueryResult<InfiniteData<Page>>;

const make = (over: Partial<Record<keyof Q, unknown>>) =>
  ({ isPending: false, data: undefined, isFetchNextPageError: false, hasNextPage: false, isFetchingNextPage: false, refetch: vi.fn(), fetchNextPage: vi.fn(), ...over }) as unknown as Q;

const view = (query: Q) =>
  render(
    <MoreRegion<Page, string> query={query} label="things" emptyMessage="None." emptyAction={<button type="button">Reset</button>} moreLabel="More" moreError="More failed.">
      {(items) => <ul>{items.map((i) => <li key={i}>{i}</li>)}</ul>}
    </MoreRegion>,
  );

describe("MoreRegion", () => {
  it("loading", () => {
    view(make({ isPending: true }));
    expect(screen.getByRole("status", { name: "Loading things" })).toBeInTheDocument();
  });

  it("error retries", async () => {
    const q = make({});
    view(q);
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(q.refetch).toHaveBeenCalled();
  });

  it("empty shows message and action", () => {
    view(make({ data: { pages: [{ items: [], next: null }], pageParams: [null] } }));
    expect(screen.getByText("None.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reset" })).toBeInTheDocument();
  });

  it("full shows items, next-page error and more button", async () => {
    const q = make({ data: { pages: [{ items: ["Alder", "Bea"], next: "c" }], pageParams: [null] }, hasNextPage: true, isFetchNextPageError: true });
    view(q);
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
    expect(screen.getByRole("alert")).toHaveTextContent("More failed.");
    await userEvent.click(screen.getByRole("button", { name: "More" }));
    expect(q.fetchNextPage).toHaveBeenCalled();
  });
});
