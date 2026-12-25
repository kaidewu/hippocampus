import type { UseQueryResult } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { SearchFacets, SearchParams } from "../types/api";
import { FilterBar } from "./FilterBar";

type Facets = UseQueryResult<SearchFacets>;
const facets = (o: Partial<Facets>) => ({ isPending: false, isError: false, data: undefined, refetch: vi.fn(), ...o }) as unknown as Facets;
const full = facets({ data: { clients: ["notes-app"], langs: ["es", "en", "und"] } });

function show(params: SearchParams, f: Facets = full, onChange = vi.fn(), onClear = vi.fn()) {
  render(<FilterBar params={params} facets={f} onChange={onChange} onClear={onClear} />);
  return onChange;
}

describe("FilterBar", () => {
  it("labels every control", () => {
    show({ q: "x" });
    for (const name of ["Type", "From", "To", "Language", "Written by", "Client"]) {
      expect(screen.getByLabelText(name)).toBeInTheDocument();
    }
  });

  it("loading facets", () => {
    show({ q: "x" }, facets({ isPending: true }));
    expect(screen.getByLabelText("Language")).toBeDisabled();
    expect(screen.getByLabelText("Client")).toBeDisabled();
    expect(screen.getAllByText("Loading…")).toHaveLength(2);
  });

  it("empty facets", () => {
    show({ q: "x" }, facets({ data: { clients: [], langs: [] } }));
    expect(screen.getByLabelText("Client")).toBeDisabled();
    expect(screen.getAllByText("None yet")).toHaveLength(2);
  });

  it("error facets retry", async () => {
    const f = facets({ isError: true });
    show({ q: "x" }, f);
    expect(screen.getByText(/Could not load filter values/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(f.refetch).toHaveBeenCalled();
  });

  it("full facets use language names", () => {
    show({ q: "x" });
    expect(screen.getByRole("option", { name: "Spanish (es)" })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: "Undetermined" })).toBeInTheDocument();
  });

  it("keeps a set value selected when facets are loading, failed or lacking it", () => {
    const p: SearchParams = { q: "x", lang: "pt", client: "old-client" };
    for (const f of [facets({ isPending: true }), facets({ isError: true }), full]) {
      const { unmount } = render(<FilterBar params={p} facets={f} onChange={vi.fn()} onClear={vi.fn()} />);
      expect(screen.getByLabelText("Language")).toHaveValue("pt");
      expect(screen.getByLabelText("Client")).toHaveValue("old-client");
      unmount();
    }
  });

  it("emits changes", async () => {
    const onChange = show({ q: "x" });
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Person");
    expect(onChange).toHaveBeenLastCalledWith({ q: "x", type: "Person" });
    await userEvent.selectOptions(screen.getByLabelText("Language"), "es");
    expect(onChange).toHaveBeenLastCalledWith({ q: "x", lang: "es" });
    await userEvent.selectOptions(screen.getByLabelText("Written by"), "agent");
    expect(onChange).toHaveBeenLastCalledWith({ q: "x", author: "agent" });
    await userEvent.selectOptions(screen.getByLabelText("Client"), "notes-app");
    expect(onChange).toHaveBeenLastCalledWith({ q: "x", client: "notes-app" });
    await userEvent.type(screen.getByLabelText("From"), "2026-01-02");
    expect(onChange).toHaveBeenLastCalledWith({ q: "x", from: "2026-01-02" });
  });

  it("date inputs are linked", () => {
    show({ q: "x", from: "2026-01-01", to: "2026-02-01" });
    expect(screen.getByLabelText("From")).toHaveAttribute("type", "date");
    expect(screen.getByLabelText("From")).toHaveAttribute("max", "2026-02-01");
    expect(screen.getByLabelText("To")).toHaveAttribute("min", "2026-01-01");
  });

  it("clear filters only when set", async () => {
    const { unmount } = render(<FilterBar params={{ q: "x" }} facets={full} onChange={vi.fn()} onClear={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();
    unmount();
    const onChange = vi.fn();
    const onClear = vi.fn();
    show({ q: "x", type: "Place", author: "user" }, full, onChange, onClear);
    await userEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(onClear).toHaveBeenCalledOnce();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("commits valid dates, replacing until the field loses focus", () => {
    const onChange = show({ q: "x" });
    const from = screen.getByLabelText("From");
    fireEvent.change(from, { target: { value: "0002-03-14" } });
    expect(from).toHaveValue("0002-03-14");
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.change(from, { target: { value: "2026-03-14" } });
    expect(onChange.mock.lastCall).toEqual([{ q: "x", from: "2026-03-14" }]);
    fireEvent.change(from, { target: { value: "2026-03-15" } });
    expect(onChange.mock.lastCall).toEqual([{ q: "x", from: "2026-03-15" }, true]);
    fireEvent.blur(from);
    expect(from).toHaveValue("");
    fireEvent.change(from, { target: { value: "2026-03-16" } });
    expect(onChange.mock.lastCall).toEqual([{ q: "x", from: "2026-03-16" }]);
  });
});
