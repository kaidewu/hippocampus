import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "../api/client";
import { createApp } from "../router";
import type { DeviceStatus, SettingsResponse } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

type Init = { method?: string; body?: unknown };

const dev = (id: string, name: string, over: Partial<DeviceStatus> = {}): DeviceStatus => ({
  token_id: id, name, created_at: new Date(2026, 2, 1).getTime(), revoked_at: null, last_seen_at: null, pull_cursor: null, device_id: null, ...over,
});
const revoked = { revoked_at: new Date(2026, 2, 3).getTime() };

let devices: DeviceStatus[];
let managed: boolean;
let read: () => Promise<SettingsResponse>;
let write: (path: string) => Promise<void>;

const current = async (): Promise<SettingsResponse> => ({ password_managed: managed, head: 10, devices });
const revoke = async (path: string) => {
  devices = devices.map((d) => (path.endsWith(`/${d.token_id}`) ? { ...d, ...revoked } : d));
};
const fail = (error: unknown) => () => Promise.reject(error);
const expire = () => {
  api.getSession.mockRejectedValue(new UnauthorizedError(null));
  return Promise.reject(new UnauthorizedError(null));
};

function held<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => (resolve = res));
  return { promise, resolve };
}

function mount() {
  const app = createApp(createMemoryHistory({ initialEntries: ["/settings"] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

const calls = (method: string) =>
  api.apiFetch.mock.calls.filter(([, init]) => ((init as Init | undefined)?.method ?? "GET") === method) as [string, Init?][];
const openRevoke = async (name: string) => {
  await userEvent.click(await screen.findByRole("button", { name: `Revoke ${name}` }));
  return screen.getByRole("dialog", { name: `Revoke ${name}?` });
};
const confirmRevoke = async (name: string) =>
  userEvent.click(within(await openRevoke(name)).getByRole("button", { name: "Revoke device" }));
const changePassword = async () => {
  await userEvent.type(await screen.findByLabelText("Current password"), "invented-old-password");
  await userEvent.type(screen.getByLabelText("New password"), "invented-new-password");
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
};
const toLogin = async (router: ReturnType<typeof mount>["router"]) => {
  await waitFor(() => expect(router.state.location.pathname).toBe("/login"));
  expect(router.state.location.href).toBe("/login?next=%2Fsettings");
};

beforeEach(() => {
  vi.resetAllMocks();
  devices = [dev("t1", "laptop"), dev("t2", "desk")];
  managed = false;
  read = current;
  write = async (path) => (path.startsWith("/api/settings/devices/") ? revoke(path) : undefined);
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.apiFetch.mockImplementation((path: string, init?: Init) => (init?.method ? write(path) : read()));
});

afterEach(() => {
  for (const [path, init] of api.apiFetch.mock.calls as [string, Init?][]) {
    if (!init?.method) continue;
    expect(`${init.method} ${path}`).toMatch(/^(DELETE \/api\/settings\/devices\/[^/]+|POST \/api\/settings\/password)$/);
  }
});

describe("settings routes: revoke", () => {
  it("sends the DELETE, refetches and lists the device as revoked", async () => {
    mount();
    await confirmRevoke("laptop");
    expect(await screen.findByText("Revoked devices (1)")).toBeInTheDocument();
    expect(calls("DELETE").map(([p]) => p)).toEqual(["/api/settings/devices/t1"]);
    expect(calls("GET")).toHaveLength(2);
    expect(within(screen.getByRole("table", { name: "Revoked devices", hidden: true })).getByText("laptop")).toBeInTheDocument();
  });

  it("treats 409 as done", async () => {
    write = async (path) => {
      await revoke(path);
      throw new ApiError(409, { error: "already_revoked" });
    };
    mount();
    await confirmRevoke("laptop");
    expect(await screen.findByText("laptop revoked.")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls("GET")).toHaveLength(2);
  });

  it("keeps the dialog open with its error after a 500", async () => {
    write = fail(new ApiError(500, null));
    mount();
    await confirmRevoke("laptop");
    expect(await within(screen.getByRole("dialog")).findByRole("alert")).toHaveTextContent("Could not revoke this device. Try again.");
    expect(screen.queryByText("laptop revoked.")).toBeNull();
  });

  it("a cancelled revoke that succeeds is reported without closing the next dialog", async () => {
    const gate = held<void>();
    write = (path) => gate.promise.then(() => revoke(path));
    mount();
    await confirmRevoke("laptop");
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    await openRevoke("desk");
    await act(async () => gate.resolve());
    expect(await screen.findByText("laptop revoked.")).toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Revoke desk?" })).toBeInTheDocument();
  });
});

describe("settings routes: password", () => {
  it("success sends exactly the two fields and clears them", async () => {
    mount();
    await changePassword();
    expect(await screen.findByText(/Password changed/)).toBeInTheDocument();
    expect(screen.getByLabelText("Current password")).toHaveValue("");
    expect(screen.getByLabelText("New password")).toHaveValue("");
    expect(calls("POST")).toEqual([
      ["/api/settings/password", { method: "POST", body: { current: "invented-old-password", new: "invented-new-password" } }],
    ]);
  });

  it("wrong password flags and focuses the field, and stays", async () => {
    write = fail(new ApiError(403, { error: "wrong_password" }));
    const { router } = mount();
    await changePassword();
    expect(await screen.findByText("Current password is wrong.")).toBeInTheDocument();
    expect(screen.getByLabelText("Current password")).toHaveFocus();
    expect(router.state.location.pathname).toBe("/settings");
  });

  it("429 shows the seconds", async () => {
    write = fail(new ApiError(429, { error: "locked", retry_after_secs: 900 }));
    mount();
    await changePassword();
    expect(await screen.findByText("Too many attempts. Try again in 900 s.")).toBeInTheDocument();
  });

  it("managed: neither form nor notice while loading, then only the notice", async () => {
    managed = true;
    const gate = held<void>();
    read = () => gate.promise.then(current);
    mount();
    await screen.findByRole("status", { name: "Loading password settings" });
    expect(screen.queryByLabelText("Current password")).toBeNull();
    expect(screen.queryByText(/set by the deployment secret/)).toBeNull();
    await act(async () => gate.resolve());
    expect(await screen.findByText(/set by the deployment secret/)).toBeInTheDocument();
    expect(screen.queryByLabelText("Current password")).toBeNull();
  });

  it("failed read: the form shows and keeps typed text through Retry", { timeout: 10_000 }, async () => {
    read = fail(new ApiError(500, null));
    mount();
    const retry = await screen.findByRole("button", { name: "Retry" }, { timeout: 4000 });
    await userEvent.type(screen.getByLabelText("Current password"), "invented-typing");
    const gate = held<void>();
    read = () => gate.promise.then(current);
    await userEvent.click(retry);
    await screen.findByRole("status", { name: "Loading devices" });
    expect(screen.getByLabelText("Current password")).toHaveValue("invented-typing");
    await act(async () => gate.resolve());
    expect(await screen.findByRole("table", { name: "Linked devices" })).toBeInTheDocument();
    expect(screen.getByLabelText("Current password")).toHaveValue("invented-typing");
  });
});

describe("settings routes: session and appearance", () => {
  it("an expired session on the read goes to login", async () => {
    read = expire;
    const { router } = mount();
    await toLogin(router);
  });

  it("an expired session on revoke goes to login", async () => {
    write = expire;
    const { router } = mount();
    await confirmRevoke("laptop");
    await toLogin(router);
  });

  it("an expired session on the password change goes to login", async () => {
    write = expire;
    const { router } = mount();
    await changePassword();
    await toLogin(router);
  });

  it("changing the theme sends nothing", async () => {
    mount();
    await screen.findByRole("table", { name: "Linked devices" });
    const before = api.apiFetch.mock.calls.length;
    await userEvent.click(screen.getByRole("radio", { name: "Grove" }));
    expect(document.documentElement.dataset.palette).toBe("grove");
    expect(api.apiFetch.mock.calls).toHaveLength(before);
  });
});
