import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { describe, expect, it } from "vitest";
import { setMode } from "../lib/appearance";
import { AppearanceToggle } from "./AppearanceToggle";

const button = () => screen.getByRole("button", { name: /^Appearance:/ });
const modes = () => Array.from(button().querySelectorAll("g")).map((g) => g.dataset.mode);

describe("AppearanceToggle", () => {
  it("starts on System with title equal to the name", () => {
    render(<AppearanceToggle />);
    expect(button()).toHaveAccessibleName("Appearance: System. Switch to Light");
    expect(button()).toHaveAttribute("title", "Appearance: System. Switch to Light");
    expect(modes()).toEqual(["system"]);
  });

  it("cycles light, dark, system and persists", async () => {
    render(<AppearanceToggle />);
    await userEvent.click(button());
    expect(button()).toHaveAccessibleName("Appearance: Light. Switch to Dark");
    expect(document.documentElement.dataset.scheme).toBe("light");
    expect(localStorage.getItem("hippocampus-mode")).toBe("light");
    expect(modes()).toEqual(["light"]);
    await userEvent.click(button());
    expect(button()).toHaveAccessibleName("Appearance: Dark. Switch to System");
    expect(document.documentElement.dataset.scheme).toBe("dark");
    expect(modes()).toEqual(["dark"]);
    await userEvent.click(button());
    expect(button()).toHaveAccessibleName("Appearance: System. Switch to Light");
    expect(localStorage.getItem("hippocampus-mode")).toBeNull();
  });

  it("is keyboard operable and keeps focus", async () => {
    render(<AppearanceToggle />);
    await userEvent.tab();
    expect(button()).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(button()).toHaveAccessibleName("Appearance: Light. Switch to Dark");
    await userEvent.keyboard(" ");
    expect(button()).toHaveAccessibleName("Appearance: Dark. Switch to System");
    expect(button()).toHaveFocus();
  });

  it("shows a stored mode at mount", () => {
    localStorage.setItem("hippocampus-mode", "dark");
    render(<AppearanceToggle />);
    expect(button()).toHaveAccessibleName("Appearance: Dark. Switch to System");
  });

  it("follows changes made elsewhere", () => {
    render(<AppearanceToggle />);
    act(() => setMode("dark"));
    expect(button()).toHaveAccessibleName("Appearance: Dark. Switch to System");
  });
});
