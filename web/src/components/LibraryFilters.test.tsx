import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { LibraryFilters } from "./LibraryFilters";

describe("LibraryFilters", () => {
  it("labels each entity control and clears the cursor on change", async () => {
    const onChange = vi.fn();
    render(<LibraryFilters params={{ after: "c" }} onChange={onChange} onClear={vi.fn()} />);
    expect(screen.getByLabelText("Sort")).toBeInTheDocument();
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Place");
    expect(onChange).toHaveBeenCalledWith({ type: "Place" });
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();
  });

  it("document controls: labels, linked date bounds, clear only with a filter", async () => {
    const onChange = vi.fn();
    const onClear = vi.fn();
    render(<LibraryFilters params={{ view: "documents", kind: "journal", from: "2026-01-01", to: "2026-02-01", before: "b" }} onChange={onChange} onClear={onClear} />);
    for (const name of ["Kind", "Written by", "From", "To", "Sort"]) expect(screen.getByLabelText(name)).toBeInTheDocument();
    expect(screen.getByLabelText("From")).toHaveAttribute("type", "date");
    expect(screen.getByLabelText("From")).toHaveAttribute("max", "2026-02-01");
    expect(screen.getByLabelText("To")).toHaveAttribute("min", "2026-01-01");
    await userEvent.selectOptions(screen.getByLabelText("Written by"), "agent");
    expect(onChange).toHaveBeenLastCalledWith({ view: "documents", kind: "journal", from: "2026-01-01", to: "2026-02-01", author: "agent" });
    onChange.mockClear();
    await userEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(onClear).toHaveBeenCalledTimes(1);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("commits a valid typed date and ignores a half-typed year", () => {
    const onChange = vi.fn();
    render(<LibraryFilters params={{ view: "documents" }} onChange={onChange} onClear={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("From"), { target: { value: "0002-01-01" } });
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText("From"), { target: { value: "2026-03-02" } });
    expect(onChange).toHaveBeenCalledWith({ view: "documents", from: "2026-03-02" });
  });
});
