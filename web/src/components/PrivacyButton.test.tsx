import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { isConcealed, reveal } from "../lib/privacy";
import { ConfirmDialog } from "./ConfirmDialog";
import { PrivacyButton } from "./PrivacyButton";

afterEach(() => reveal());

describe("PrivacyButton", () => {
  it("names itself and its shortcut", () => {
    render(<PrivacyButton />);
    const button = screen.getByRole("button", { name: "Hide the wiki" });
    expect(button).toHaveAttribute("aria-keyshortcuts", "Alt+Shift+H");
    expect(button.title).toContain("Shift+H");
  });

  it("hides on click and leaves focus on what the reader was using", async () => {
    render(<ConfirmDialog open title="Revoke?" body="Gone." confirmLabel="Revoke" pending={false} error={null} onConfirm={() => {}} onCancel={() => {}} />);
    const dialog = screen.getByRole("dialog");
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    expect(cancel).toHaveFocus();
    await userEvent.click(within(dialog).getByRole("button", { name: "Hide the wiki" }));
    expect(isConcealed()).toBe(true);
    expect(cancel).toHaveFocus();
  });
});
