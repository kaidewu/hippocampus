import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createQueryClient } from "../queryClient";
import { PasswordForm } from "./PasswordForm";

const api = vi.hoisted(() => ({ changePassword: vi.fn() }));
vi.mock("../api/settings", () => api);

const unauthorized = vi.fn();

function mount(managed = false) {
  render(
    <QueryClientProvider client={createQueryClient(unauthorized)}>
      <PasswordForm managed={managed} />
    </QueryClientProvider>,
  );
}

async function submit() {
  await userEvent.type(screen.getByLabelText("Current password"), "zq-canary-old-password");
  await userEvent.type(screen.getByLabelText("New password"), "zq-canary-new-password");
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
}

beforeEach(() => {
  vi.resetAllMocks();
  unauthorized.mockReset();
});

describe("PasswordForm", () => {
  it("has a hidden username and autocomplete hints", () => {
    mount();
    expect(document.querySelector("input[name=username]")).toHaveAttribute("autocomplete", "username");
    expect(screen.getByLabelText("Current password")).toHaveAttribute("autocomplete", "current-password");
    expect(screen.getByLabelText("New password")).toHaveAttribute("autocomplete", "new-password");
    expect(screen.getByLabelText("New password")).toHaveAccessibleDescription(/16 to 256 characters/);
  });

  it("wrong_password 403 flags the field and does not leave the page", async () => {
    api.changePassword.mockRejectedValue(new ApiError(403, { error: "wrong_password" }));
    mount();
    await submit();
    expect(await screen.findByText("Current password is wrong.")).toBeInTheDocument();
    expect(screen.getByLabelText("Current password")).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByLabelText("Current password")).toHaveFocus();
    expect(unauthorized).not.toHaveBeenCalled();
  });

  it("forbidden 403 gives generic copy without field errors", async () => {
    api.changePassword.mockRejectedValue(new ApiError(403, { error: "forbidden" }));
    mount();
    await submit();
    expect(await screen.findByText("The cloud did not answer. Try again.")).toBeInTheDocument();
    expect(screen.getByLabelText("Current password")).not.toHaveAttribute("aria-invalid");
  });

  it("429 shows seconds", async () => {
    api.changePassword.mockRejectedValue(new ApiError(429, { error: "locked", retry_after_secs: 30 }));
    mount();
    await submit();
    expect(await screen.findByText("Too many attempts. Try again in 30 s.")).toBeInTheDocument();
  });

  it("400 invalid_password turns the hint into an error", async () => {
    api.changePassword.mockRejectedValue(new ApiError(400, { error: "invalid_password" }));
    mount();
    await submit();
    expect(await screen.findByText("New password is not valid.")).toHaveAttribute("role", "alert");
    expect(screen.getByText(/16 to 256 characters/)).toHaveClass("form-error");
    expect(screen.getByLabelText("New password")).toHaveAttribute("aria-invalid", "true");
  });

  it("409 shows the managed copy", async () => {
    api.changePassword.mockRejectedValue(new ApiError(409, { error: "managed" }));
    mount();
    await submit();
    expect(await screen.findByText(/set by the deployment secret/)).toBeInTheDocument();
  });

  it("success clears fields and announces", async () => {
    api.changePassword.mockResolvedValue(undefined);
    mount();
    await submit();
    expect(await screen.findByRole("status")).toHaveTextContent("Password changed. Other sessions were signed out.");
    expect(screen.getByLabelText("Current password")).toHaveValue("");
    expect(screen.getByLabelText("New password")).toHaveValue("");
    expect(api.changePassword).toHaveBeenCalledWith({ current: "zq-canary-old-password", new: "zq-canary-new-password" });
  });

  it("managed replaces the form with the notice", () => {
    mount(true);
    expect(screen.queryByLabelText("Current password")).toBeNull();
    expect(screen.getByText(/set by the deployment secret/)).toBeInTheDocument();
  });
});
