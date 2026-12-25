import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NODE_TYPES, typeLabel } from "../lib/nodeTypes";
import { GraphFilters } from "./GraphFilters";

describe("GraphFilters", () => {
  afterEach(() => vi.unstubAllGlobals());

  it.each([true, false])("opens by the wide query (%s), decided once", (wide) => {
    const matchMedia = vi.fn((query: string) => ({ matches: wide && query === "(min-width: 64rem)" }));
    vi.stubGlobal("matchMedia", matchMedia);
    const { container, rerender } = render(<GraphFilters params={{}} onChange={vi.fn()} />);
    rerender(<GraphFilters params={{ hide: "Term" }} onChange={vi.fn()} />);
    expect(container.querySelector("details")!.open).toBe(wide);
    expect(matchMedia).toHaveBeenCalledTimes(1);
  });

  it("counts hidden types in the summary, not Self", () => {
    const { container, rerender } = render(<GraphFilters params={{ self: "show" }} onChange={vi.fn()} />);
    const summary = () => container.querySelector("summary")!;
    expect(summary()).toHaveTextContent(/^Types$/);
    rerender(<GraphFilters params={{ hide: "Theme,Term" }} onChange={vi.fn()} />);
    expect(summary()).toHaveTextContent("Types, 2 hidden");
  });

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

  it("toggles the unlinked filter", async () => {
    const onChange = vi.fn();
    render(<GraphFilters params={{ hide: "Term" }} onChange={onChange} />);
    await userEvent.click(screen.getByLabelText("Hide entities with no links in view"));
    expect(onChange).toHaveBeenLastCalledWith({ hide: "Term", unlinked: "hide" });
    expect(screen.queryByText(/stays on/)).toBeNull();
  });

  it("in Focus locks the focused type and the unlinked filter, with a note", () => {
    const { rerender } = render(<GraphFilters params={{}} onChange={vi.fn()} focusType="Theme" />);
    expect(screen.getByLabelText("Theme")).toBeDisabled();
    expect(screen.getByLabelText("Person")).toBeEnabled();
    expect(screen.getByLabelText("Show Self")).toBeEnabled();
    expect(screen.getByLabelText("Hide entities with no links in view")).toBeDisabled();
    expect(screen.getByText(/type stays on/)).toBeInTheDocument();
    rerender(<GraphFilters params={{ self: "show" }} onChange={vi.fn()} focusType="Self" />);
    expect(screen.getByLabelText("Show Self")).toBeDisabled();
  });
});
