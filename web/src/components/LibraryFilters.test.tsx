import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { LibraryFilters } from "./LibraryFilters";

describe("LibraryFilters", () => {
  it("labels each entity control and clears the cursor on change", async () => {
    const onChange = vi.fn();
    render(<LibraryFilters params={{ after: "c" }} onChange={onChange} />);
    expect(screen.getByLabelText("Sort")).toBeInTheDocument();
    await userEvent.selectOptions(screen.getByLabelText("Type"), "Place");
    expect(onChange).toHaveBeenCalledWith({ type: "Place" });
    expect(screen.queryByRole("button", { name: "Clear filters" })).toBeNull();
  });

  it("document controls: labels, linked date bounds, clear only with a filter", async () => {
    const onChange = vi.fn();
    render(<LibraryFilters params={{ view: "documents", kind: "journal", from: "2026-01-01", to: "2026-02-01", before: "b" }} onChange={onChange} />);
    for (const name of ["Kind", "Written by", "From", "To", "Sort"]) expect(screen.getByLabelText(name)).toBeInTheDocument();
    expect(screen.getByLabelText("From")).toHaveAttribute("type", "date");
    expect(screen.getByLabelText("From")).toHaveAttribute("max", "2026-02-01");
    expect(screen.getByLabelText("To")).toHaveAttribute("min", "2026-01-01");
    await userEvent.selectOptions(screen.getByLabelText("Written by"), "agent");
    expect(onChange).toHaveBeenLastCalledWith({ view: "documents", kind: "journal", from: "2026-01-01", to: "2026-02-01", author: "agent" });
    await userEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(onChange).toHaveBeenLastCalledWith({ view: "documents" });
  });
});
