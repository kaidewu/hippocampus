import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { GraphNode } from "../types/api";
import { GraphFind } from "./GraphFind";

const node = (i: number, name: string): GraphNode => ({ handle: `n:${i}`, name, node_type: "Person", degree: 1 });
const nodes = [...Array.from({ length: 10 }, (_, i) => node(i, `Vela ${i}`)), node(10, "Orla")];

function mount() {
  const onPick = vi.fn();
  render(<><GraphFind nodes={nodes} onPick={onPick} /><button type="button">elsewhere</button></>);
  return { onPick, field: screen.getByLabelText("Find on this map") };
}
const results = () => within(screen.queryByRole("list") ?? document.body).queryAllByRole("button", { name: /^Vela|^Orla/ });

describe("GraphFind", () => {
  it("shows up to 8 results with a count, and Enter only moves to the first", async () => {
    const { onPick, field } = mount();
    await userEvent.type(field, "vela");
    expect(results()).toHaveLength(8);
    expect(screen.getByRole("status")).toHaveTextContent("8 of 10 matches");
    await userEvent.keyboard("{Enter}");
    expect(results()[0]).toHaveFocus();
    expect(onPick).not.toHaveBeenCalled();
  });

  it("picks a result, clearing the field", async () => {
    const { onPick, field } = mount();
    await userEvent.type(field, "orl");
    await userEvent.click(results()[0]!);
    expect(onPick).toHaveBeenCalledExactlyOnceWith("n:10");
    expect(field).toHaveValue("");
    expect(screen.queryByRole("list")).toBeNull();
  });

  it("calls nothing without a match, Enter included", async () => {
    const { onPick, field } = mount();
    await userEvent.type(field, "zzz{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("No match in this view.");
    expect(field).toHaveFocus();
    expect(onPick).not.toHaveBeenCalled();
  });

  it("closes on Escape, from the field or a result, and stops it there", async () => {
    const outer = vi.fn();
    document.addEventListener("keydown", outer);
    const { field } = mount();
    await userEvent.type(field, "vela{Enter}");
    outer.mockClear();
    await userEvent.keyboard("{Escape}");
    expect(field).toHaveFocus();
    expect(screen.queryByRole("list")).toBeNull();
    expect(outer).not.toHaveBeenCalled();
    await userEvent.keyboard("{Escape}");
    expect(outer).toHaveBeenCalled();
    document.removeEventListener("keydown", outer);
  });

  it("takes another label", () => {
    render(<GraphFind label="From" nodes={nodes} onPick={() => {}} />);
    expect(screen.getByLabelText("From")).toBeInTheDocument();
  });

  it("closes when focus leaves", async () => {
    const { field } = mount();
    await userEvent.type(field, "vela");
    await userEvent.click(screen.getByRole("button", { name: "elsewhere" }));
    expect(screen.queryByRole("list")).toBeNull();
  });
});
