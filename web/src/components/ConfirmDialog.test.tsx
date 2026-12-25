import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ConfirmDialog } from "./ConfirmDialog";

const props = { title: "Revoke laptop?", body: "laptop loses access.", confirmLabel: "Revoke device", pending: false, error: null };

describe("ConfirmDialog", () => {
  it("opens modally when open becomes true", () => {
    const spy = vi.spyOn(HTMLDialogElement.prototype, "showModal");
    const { rerender } = render(<ConfirmDialog {...props} open={false} onConfirm={() => {}} onCancel={() => {}} />);
    expect(spy).not.toHaveBeenCalled();
    rerender(<ConfirmDialog {...props} open onConfirm={() => {}} onCancel={() => {}} />);
    expect(spy).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("dialog", { name: "Revoke laptop?" })).toBeInTheDocument();
    spy.mockRestore();
  });

  it("puts autofocus Cancel first and confirm last", () => {
    render(<ConfirmDialog {...props} open onConfirm={() => {}} onCancel={() => {}} />);
    const buttons = screen.getAllByRole("button");
    expect(buttons.map((b) => b.getAttribute("aria-label") ?? b.textContent)).toEqual(["Hide the wiki", "Cancel", "Revoke device"]);
    expect(buttons[1]).toHaveFocus();
  });

  it("maps the close event to cancel", () => {
    const onCancel = vi.fn();
    render(<ConfirmDialog {...props} open onConfirm={() => {}} onCancel={onCancel} />);
    screen.getByRole("dialog").dispatchEvent(new Event("close"));
    expect(onCancel).toHaveBeenCalled();
  });

  it("confirms on click", async () => {
    const onConfirm = vi.fn();
    render(<ConfirmDialog {...props} open onConfirm={onConfirm} onCancel={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: "Revoke device" }));
    expect(onConfirm).toHaveBeenCalled();
  });

  it("disables confirm while pending and shows errors", () => {
    render(<ConfirmDialog {...props} open pending error="Could not revoke." onConfirm={() => {}} onCancel={() => {}} />);
    expect(screen.getByRole("button", { name: "Revoke device" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Revoke device" })).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("alert")).toHaveTextContent("Could not revoke.");
  });
});
