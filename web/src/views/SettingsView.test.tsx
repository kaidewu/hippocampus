import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { storedPalette } from "../lib/appearance";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { DeviceStatus, SettingsResponse } from "../types/api";

const api = vi.hoisted(() => ({ getSettings: vi.fn(), revokeDevice: vi.fn(), changePassword: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/settings", async () => {
  const { queryOptions } = await import("@tanstack/react-query");
  return {
    getSettings: api.getSettings,
    revokeDevice: api.revokeDevice,
    changePassword: api.changePassword,
    settingsQueryOptions: () => queryOptions({ queryKey: ["settings"] as const, queryFn: () => api.getSettings() }),
  };
});
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const dev = (id: string, name: string, over: Partial<DeviceStatus> = {}): DeviceStatus => ({
  token_id: id, name, created_at: new Date(2026, 2, 1).getTime(), revoked_at: null, last_seen_at: null, pull_cursor: null, device_id: null, ...over,
});
const settings = (devices: DeviceStatus[], managed = false): SettingsResponse => ({ password_managed: managed, head: 10, devices });

function mount() {
  const app = createApp(createMemoryHistory({ initialEntries: ["/settings"] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
});

describe("SettingsView", () => {
  it("loading", async () => {
    api.getSettings.mockReturnValue(new Promise(() => {}));
    mount();
    expect(await screen.findByRole("status", { name: "Loading devices" })).toBeInTheDocument();
    expect(screen.getByRole("status", { name: "Loading password settings" })).toBeInTheDocument();
    expect(screen.queryByLabelText("Current password")).toBeNull();
  });

  it("empty", async () => {
    api.getSettings.mockResolvedValue(settings([]));
    mount();
    expect(await screen.findByText(/No devices linked yet/)).toBeInTheDocument();
  });

  it("error then retry", { timeout: 8000 }, async () => {
    api.getSettings.mockRejectedValueOnce(new ApiError(500, null)).mockRejectedValueOnce(new ApiError(500, null)).mockResolvedValue(settings([dev("t1", "laptop")]));
    mount();
    expect(await screen.findByText("Could not load devices.", {}, { timeout: 4000 })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("table", { name: "Linked devices" })).toBeInTheDocument();
  });

  it("full: active table and revoked details", async () => {
    api.getSettings.mockResolvedValue(settings([dev("t1", "laptop"), dev("t2", "desk", { revoked_at: new Date(2026, 2, 3).getTime() })]));
    mount();
    const active = await screen.findByRole("table", { name: "Linked devices" });
    expect(within(active).getByText("laptop")).toBeInTheDocument();
    expect(screen.getByText("Revoked devices (1)")).toBeInTheDocument();
  });

  it("revoke needs confirmation, then refetches and moves focus", async () => {
    api.getSettings.mockResolvedValueOnce(settings([dev("t1", "laptop")])).mockResolvedValue(settings([dev("t1", "laptop", { revoked_at: 5 })]));
    api.revokeDevice.mockResolvedValue(undefined);
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Revoke laptop" }));
    expect(api.revokeDevice).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog", { name: "Revoke laptop?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Revoke device" }));
    expect(api.revokeDevice.mock.calls[0]?.[0]).toBe("t1");
    expect(await screen.findByText("laptop revoked.")).toBeInTheDocument();
    expect(await screen.findByText("Revoked devices (1)")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("heading", { name: "Devices" })).toHaveFocus());
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("cancel does not revoke", async () => {
    api.getSettings.mockResolvedValue(settings([dev("t1", "laptop")]));
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Revoke laptop" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    expect(api.revokeDevice).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("revoke failure shows an alert in the dialog", async () => {
    api.getSettings.mockResolvedValue(settings([dev("t1", "laptop")]));
    api.revokeDevice.mockRejectedValue(new ApiError(500, null));
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Revoke laptop" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Revoke device" }));
    expect(await within(screen.getByRole("dialog")).findByRole("alert")).toHaveTextContent("Could not revoke");
  });

  it("managed password shows the notice instead of the form", async () => {
    api.getSettings.mockResolvedValue(settings([], true));
    mount();
    expect(await screen.findByText(/set by the deployment secret/)).toBeInTheDocument();
    expect(screen.queryByLabelText("Current password")).toBeNull();
  });

  describe("color theme", () => {
    const radios = () => within(screen.getByRole("group", { name: "Color theme" })).getAllByRole("radio");

    it("lists five palettes with Synapse checked by default", async () => {
      api.getSettings.mockReturnValue(new Promise(() => {}));
      mount();
      await screen.findByRole("status", { name: "Loading devices" });
      expect(radios().map((r) => r.getAttribute("value"))).toEqual(["synapse", "grove", "echo", "tide", "graphite"]);
      expect(radios().filter((r) => (r as HTMLInputElement).checked).map((r) => r.getAttribute("value"))).toEqual(["synapse"]);
    });

    it("applies on click, moves with arrow keys, and persists across remount", async () => {
      api.getSettings.mockResolvedValue(settings([]));
      mount();
      await userEvent.click(await screen.findByRole("radio", { name: "Grove" }));
      expect(screen.getByRole("radio", { name: "Grove" })).toBeChecked();
      expect(document.documentElement.dataset.palette).toBe("grove");
      expect(storedPalette()).toBe("grove");
      await userEvent.keyboard("{ArrowDown}");
      expect(screen.getByRole("radio", { name: "Echo" })).toBeChecked();
      expect(document.documentElement.dataset.palette).toBe("echo");
      expect(api.getSettings).toHaveBeenCalledTimes(1);
    });

    it("remount shows the stored palette", async () => {
      api.getSettings.mockResolvedValue(settings([]));
      localStorage.setItem("hippocampus-palette", "echo");
      mount();
      expect(await screen.findByRole("radio", { name: "Echo" })).toBeChecked();
    });

    it("renders after a failed read", { timeout: 8000 }, async () => {
      api.getSettings.mockRejectedValue(new ApiError(500, null));
      mount();
      expect(await screen.findByText("Could not load devices.", {}, { timeout: 4000 })).toBeInTheDocument();
      expect(radios()).toHaveLength(5);
    });
  });
});
