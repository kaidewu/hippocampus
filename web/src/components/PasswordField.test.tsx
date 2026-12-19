import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { PasswordField } from "./PasswordField";

describe("PasswordField", () => {
  it("associates the label with the input", () => {
    render(<PasswordField label="Admin password" value="" onChange={() => {}} />);
    expect(screen.getByLabelText("Admin password")).toHaveAttribute("type", "password");
  });
  it("toggle flips type and aria-pressed", async () => {
    render(<PasswordField label="Admin password" value="x" onChange={() => {}} />);
    const toggle = screen.getByRole("button", { name: "Show password for Admin password" });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(toggle);
    expect(screen.getByLabelText("Admin password")).toHaveAttribute("type", "text");
    expect(toggle).toHaveAttribute("aria-pressed", "true");
  });
  it("takes autoComplete and a distinct toggle name", () => {
    render(<PasswordField label="New password" value="" onChange={() => {}} autoComplete="new-password" />);
    expect(screen.getByLabelText("New password")).toHaveAttribute("autocomplete", "new-password");
    expect(screen.getByRole("button", { name: "Show password for New password" })).toBeInTheDocument();
  });
});
