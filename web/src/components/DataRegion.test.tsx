import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { DataRegion } from "./DataRegion";

function Probe({ load }: { load: () => Promise<string[]> }) {
  const query = useQuery({ queryKey: ["probe"], queryFn: load, retry: false });
  return (
    <DataRegion
      query={query}
      label="notes"
      isEmpty={(d) => d.length === 0}
      empty={{ message: "No notes yet.", action: <button type="button">Add a note</button> }}
    >
      {(d) => <ul>{d.map((x) => <li key={x}>{x}</li>)}</ul>}
    </DataRegion>
  );
}

function show(load: () => Promise<string[]>) {
  const qc = new QueryClient();
  return render(<QueryClientProvider client={qc}><Probe load={load} /></QueryClientProvider>);
}

describe("DataRegion", () => {
  it("loading: busy and named", () => {
    show(() => new Promise(() => {}));
    const region = screen.getByRole("status", { name: "Loading notes" });
    expect(region).toHaveAttribute("aria-busy", "true");
  });

  it("empty: message and action", async () => {
    show(async () => []);
    expect(await screen.findByText("No notes yet.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add a note" })).toBeInTheDocument();
  });

  it("error: alert, Retry refetches", async () => {
    const load = vi.fn<() => Promise<string[]>>().mockRejectedValueOnce(new Error("x")).mockResolvedValue(["alpha"]);
    show(load);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load notes.");
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("alpha")).toBeInTheDocument();
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("full: renders children with data", async () => {
    show(async () => ["alpha", "beta"]);
    expect(await screen.findByText("beta")).toBeInTheDocument();
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });
});
