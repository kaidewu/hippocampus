import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { NODE_TYPES, typeLabel } from "../lib/nodeTypes";
import { GraphFilters } from "./GraphFilters";

describe("GraphFilters", () => {
  it("renders 13 labelled type checkboxes in family order with hidden swatches", () => {
    const { container } = render(<GraphFilters params={{ hide: "Theme" }} onChange={vi.fn()} />);
    const group = screen.getByRole("group", { name: "Types" });
    const boxes = group.querySelectorAll("input[type=checkbox]");
    expect(boxes).toHaveLength(13);
    const labels = [...group.querySelectorAll("label")].map((l) => l.textContent);
    expect(labels).toEqual(NODE_TYPES.filter((t) => t !== "Self").map(typeLabel));
    expect(screen.getByLabelText("Theme")).not.toBeChecked();
    expect(screen.getByLabelText("Person")).toBeChecked();
    for (const s of container.querySelectorAll(".type-swatch")) expect(s).toHaveAttribute("aria-hidden", "true");
  });

  it("toggling emits canonical hide", async () => {
    const onChange = vi.fn();
    render(<GraphFilters params={{ hide: "Term" }} onChange={onChange} />);
    await userEvent.click(screen.getByLabelText("Theme"));
    expect(onChange).toHaveBeenLastCalledWith({ hide: "Theme,Term" });
    await userEvent.click(screen.getByLabelText("Term"));
    expect(onChange).toHaveBeenLastCalledWith({});
  });

  it("Show Self toggles self and keeps hide", async () => {
    const onChange = vi.fn();
    const { rerender } = render(<GraphFilters params={{ hide: "Term" }} onChange={onChange} />);
    await userEvent.click(screen.getByLabelText("Show Self"));
    expect(onChange).toHaveBeenLastCalledWith({ hide: "Term", self: "show" });
    rerender(<GraphFilters params={{ self: "show" }} onChange={onChange} />);
    await userEvent.click(screen.getByLabelText("Show Self"));
    expect(onChange).toHaveBeenLastCalledWith({});
  });

  it("Show all types appears only with hide and clears it", async () => {
    const onChange = vi.fn();
    const { rerender } = render(<GraphFilters params={{}} onChange={onChange} />);
    expect(screen.queryByRole("button", { name: "Show all types" })).toBeNull();
    rerender(<GraphFilters params={{ hide: "Term", self: "show" }} onChange={onChange} />);
    await userEvent.click(screen.getByRole("button", { name: "Show all types" }));
    expect(onChange).toHaveBeenLastCalledWith({ self: "show" });
  });
});
