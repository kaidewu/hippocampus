import { countLabel, deviceLabel, formatWhen } from "../lib/format";
import type { DeviceStatus } from "../types/api";

interface DeviceTableProps {
  devices: DeviceStatus[];
  head: number;
  caption: string;
  onRevoke?: (device: DeviceStatus) => void;
}

function syncPosition(device: DeviceStatus, head: number): string {
  if (device.pull_cursor === null) return "Not synced yet";
  if (device.revoked_at !== null) return `Stopped at change ${countLabel(device.pull_cursor)}`;
  if (device.pull_cursor >= head) return `Up to date, at change ${countLabel(device.pull_cursor)}`;
  return `At change ${countLabel(device.pull_cursor)} of ${countLabel(head)}`;
}

export function DeviceTable({ devices, head, caption, onRevoke }: DeviceTableProps) {
  return (
    <table className="data-table">
      <caption>{caption}</caption>
      <thead>
        <tr>
          <th scope="col">Device</th>
          <th scope="col">Last sync</th>
          <th scope="col">Sync position</th>
          <th scope="col">{onRevoke ? "Linked" : "Revoked"}</th>
          {onRevoke && <th scope="col">Action</th>}
        </tr>
      </thead>
      <tbody>
        {devices.map((d) => (
          <tr key={d.token_id}>
            <td data-label="Device">
              {d.name}
              {d.device_id && <span className="cell-sub">{deviceLabel(d.device_id)}</span>}
            </td>
            <td data-label="Last sync">{d.last_seen_at === null ? "Never synced" : formatWhen(d.last_seen_at)}</td>
            <td data-label="Sync position">{syncPosition(d, head)}</td>
            <td data-label={onRevoke ? "Linked" : "Revoked"}>{formatWhen(onRevoke ? d.created_at : d.revoked_at)}</td>
            {onRevoke && (
              <td data-label="Action">
                <button type="button" className="danger" aria-label={`Revoke ${d.name}`} onClick={() => onRevoke(d)}>
                  Revoke
                </button>
              </td>
            )}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
