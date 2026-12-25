import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { GraphFocus } from "./GraphFocus";

describe("GraphFocus", () => {
  it("names the page, checks the current reach and reports changes", async () => {
    const onReach = vi.fn();
    const onLeave = vi.fn();
    render(<GraphFocus name="Orla" reach={2} onReach={onReach} onLeave={onLeave} />);
    expect(screen.getByRole("group", { name: "Around Orla" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "2 steps" })).toBeChecked();
    await userEvent.click(screen.getByRole("radio", { name: "Connected group" }));
    expect(onReach).toHaveBeenLastCalledWith("group");
    await userEvent.click(screen.getByRole("radio", { name: "3 steps" }));
    expect(onReach).toHaveBeenLastCalledWith(3);
    await userEvent.click(screen.getByRole("button", { name: "Leave focus" }));
    expect(onLeave).toHaveBeenCalledOnce();
  });
});
