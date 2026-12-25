import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { DeviceStatus } from "../types/api";
import { DeviceTable } from "./DeviceTable";

const dev = (over: Partial<DeviceStatus>): DeviceStatus => ({
  token_id: "t1", name: "laptop", created_at: new Date(2026, 2, 1, 8, 0).getTime(), revoked_at: null,
  last_seen_at: new Date(2026, 2, 2, 9, 5).getTime(), pull_cursor: 1240, device_id: "0193abcd-0000-7000-8000-000000000001", ...over,
});

describe("DeviceTable", () => {
  it("shows sync wording", () => {
    render(
      <DeviceTable
        caption="Linked devices"
        head={1240}
        devices={[dev({}), dev({ token_id: "t2", name: "desk", pull_cursor: 1204, last_seen_at: null, device_id: null }), dev({ token_id: "t3", name: "tablet", pull_cursor: null, device_id: null })]}
        onRevoke={() => {}}
      />,
    );
    expect(screen.getByText("Up to date, at change 1,240")).toBeInTheDocument();
    expect(screen.getByText("At change 1,204 of 1,240")).toBeInTheDocument();
    expect(screen.getByText("Not synced yet")).toBeInTheDocument();
    expect(screen.getByText("Never synced")).toBeInTheDocument();
    expect(screen.getByText("Device 0193abcd")).toBeInTheDocument();
    expect(screen.getAllByText("2026-03-02 09:05")).toHaveLength(2);
  });

  it("says where a revoked device stopped, even at the head", () => {
    const revoked_at = new Date(2026, 2, 3).getTime();
    render(<DeviceTable caption="Revoked devices" head={1240} devices={[dev({ revoked_at }), dev({ token_id: "t2", revoked_at, pull_cursor: null })]} />);
    expect(screen.getByText("Stopped at change 1,240")).toBeInTheDocument();
    expect(screen.getByText("Not synced yet")).toBeInTheDocument();
  });

  it("names the device on the revoke button", async () => {
    const onRevoke = vi.fn();
    render(<DeviceTable caption="Linked devices" head={5} devices={[dev({}), dev({ token_id: "t2", name: "desk" })]} onRevoke={onRevoke} />);
    await userEvent.click(screen.getByRole("button", { name: "Revoke desk" }));
    expect(onRevoke).toHaveBeenCalledWith(expect.objectContaining({ token_id: "t2" }));
  });

  it("revoked variant has no action column", () => {
    render(<DeviceTable caption="Revoked devices" head={5} devices={[dev({ revoked_at: new Date(2026, 2, 3, 10, 0).getTime() })]} />);
    expect(screen.queryByRole("button")).toBeNull();
    const table = screen.getByRole("table", { name: "Revoked devices" });
    expect(within(table).getByRole("columnheader", { name: "Revoked" })).toBeInTheDocument();
    expect(within(table).getByText("2026-03-03 10:00")).toBeInTheDocument();
  });
});
