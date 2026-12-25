import type { UseQueryResult } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { ActivityFacets } from "../types/api";
import { ActivityFilters } from "./ActivityFilters";

const facets = (over: Partial<Record<keyof UseQueryResult<ActivityFacets>, unknown>>) =>
  ({ isPending: false, isError: false, data: { devices: [{ id: "d1", name: "laptop" }, { id: "d2", name: null }], clients: ["zq-canary-client"] }, refetch: vi.fn(), ...over }) as unknown as UseQueryResult<ActivityFacets>;

describe("ActivityFilters", () => {
  it("labels every control and reports changes", async () => {
    const onChange = vi.fn();
    const onClear = vi.fn();
    render(<ActivityFilters params={{ op: "create" }} facets={facets({})} onChange={onChange} onClear={onClear} />);
    expect(screen.getByRole("search", { name: "Filter activity" })).toBeInTheDocument();
    for (const name of ["From", "To", "Entity", "Change", "Device", "Client"]) expect(screen.getByLabelText(name)).toBeInTheDocument();
    expect(screen.getByLabelText("From")).toHaveAttribute("type", "date");
    await userEvent.selectOptions(screen.getByLabelText("Device"), "laptop");
    expect(onChange).toHaveBeenLastCalledWith({ op: "create", device: "d1" });
  });

  it("Clear filters resets and only shows with a filter", async () => {
    const onChange = vi.fn();
    const onClear = vi.fn();
    const { rerender } = render(<ActivityFilters params={{}} facets={facets({})} onChange={onChange} onClear={onClear} />);
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();
    rerender(<ActivityFilters params={{ entity: "node" }} facets={facets({})} onChange={onChange} onClear={onClear} />);
    await userEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(onClear).toHaveBeenCalledOnce();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("facets loading disables device and client", () => {
    render(<ActivityFilters params={{}} facets={facets({ isPending: true, data: undefined })} onChange={vi.fn()} onClear={vi.fn()} />);
    expect(screen.getByLabelText("Device")).toBeDisabled();
    expect(screen.getByLabelText("Client")).toBeDisabled();
    expect(screen.getAllByText("Loading…").length).toBe(2);
    expect(screen.getByLabelText("Entity")).toBeEnabled();
  });

  it("facets empty shows only Any options", () => {
    render(<ActivityFilters params={{}} facets={facets({ data: { devices: [], clients: [] } })} onChange={vi.fn()} onClear={vi.fn()} />);
    expect(screen.getByLabelText("Device").querySelectorAll("option")).toHaveLength(1);
  });

  it("facets error shows alert with retry; dates keep working", async () => {
    const f = facets({ isError: true, data: undefined });
    render(<ActivityFilters params={{}} facets={f} onChange={vi.fn()} onClear={vi.fn()} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Could not load filter options.");
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(f.refetch).toHaveBeenCalled();
    expect(screen.getByLabelText("From")).toBeEnabled();
  });

  it.each([
    ["loaded", {}],
    ["loading", { isPending: true, data: undefined }],
    ["failed", { isError: true, data: undefined }],
  ])("shows an unknown device and client with options %s", (_, state) => {
    render(<ActivityFilters params={{ device: "gone-device", client: "gone-client" }} facets={facets(state)} onChange={vi.fn()} onClear={vi.fn()} />);
    expect(screen.getByLabelText("Device")).toHaveDisplayValue("gone-device");
    expect(screen.getByLabelText("Client")).toHaveDisplayValue("gone-client");
  });

  it("names a device without a name as the rows do", () => {
    const data = { devices: [{ id: "0b8f1c7e-1111-4222-8333-444455556666", name: null }], clients: [] };
    render(<ActivityFilters params={{}} facets={facets({ data })} onChange={vi.fn()} onClear={vi.fn()} />);
    expect(screen.getByRole("option", { name: "Device 0b8f1c7e" })).toBeInTheDocument();
  });

  it.each([["From", "from"], ["To", "to"]])("reports the %s date only once it is complete", (label, key) => {
    const onChange = vi.fn();
    render(<ActivityFilters params={{}} facets={facets({})} onChange={onChange} onClear={vi.fn()} />);
    const field = screen.getByLabelText(label) as HTMLInputElement;
    Object.defineProperty(field, "validity", { configurable: true, value: { badInput: true } });
    fireEvent.change(field, { target: { value: "2026-03-01" } });
    fireEvent.change(field, { target: { value: "" } });
    expect(onChange).toHaveBeenCalledTimes(1);
    onChange.mockClear();
    fireEvent.change(field, { target: { value: "0002-03-01" } });
    fireEvent.change(field, { target: { value: "2026-03-14" } });
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ [key]: "2026-03-14" });
  });

  it("keeps the client hint tied to the field", () => {
    render(<ActivityFilters params={{}} facets={facets({})} onChange={vi.fn()} onClear={vi.fn()} />);
    expect(screen.getByLabelText("Client")).toHaveAccessibleDescription(/carry a client/);
  });
});
