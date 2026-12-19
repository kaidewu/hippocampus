import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { revokeDevice, settingsQueryOptions } from "../api/settings";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { DataRegion } from "../components/DataRegion";
import { DeviceTable } from "../components/DeviceTable";
import { PasswordForm } from "../components/PasswordForm";
import type { DeviceStatus } from "../types/api";

export function SettingsView() {
  const settings = useQuery(settingsQueryOptions());
  const queryClient = useQueryClient();
  const heading = useRef<HTMLHeadingElement>(null);
  const [target, setTarget] = useState<DeviceStatus | null>(null);
  const [revoked, setRevoked] = useState<string | null>(null);
  const revoke = useMutation({
    mutationFn: (device: DeviceStatus) => revokeDevice(device.token_id),
    onSuccess: async (_, device) => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["settings"] }),
        queryClient.invalidateQueries({ queryKey: ["activity-facets"] }),
      ]);
      setTarget(null);
      setRevoked(device.name);
      heading.current?.focus();
    },
  });

  const close = () => {
    setTarget(null);
    revoke.reset();
  };

  return (
    <main className="container page">
      <h1>Settings</h1>
      <section className="settings-section" aria-labelledby="devices-title">
        <h2 id="devices-title" ref={heading} tabIndex={-1}>Devices</h2>
        {revoked && <p role="status">{revoked} revoked.</p>}
        <DataRegion
          query={settings}
          label="devices"
          isEmpty={(s) => s.devices.length === 0}
          empty={{ message: "No devices linked yet. Run `hippocampus cloud link <url>` on a device." }}
        >
          {(s) => {
            const active = s.devices.filter((d) => d.revoked_at === null);
            const gone = s.devices.filter((d) => d.revoked_at !== null);
            return (
              <>
                {active.length > 0 && (
                  <DeviceTable caption="Linked devices" devices={active} head={s.head} onRevoke={(d) => { setRevoked(null); setTarget(d); }} />
                )}
                {gone.length > 0 && (
                  <details className="revoked-devices">
                    <summary>Revoked devices ({gone.length})</summary>
                    <DeviceTable caption="Revoked devices" devices={gone} head={s.head} />
                  </details>
                )}
              </>
            );
          }}
        </DataRegion>
      </section>
      <section className="settings-section" aria-labelledby="password-title">
        <h2 id="password-title">Admin password</h2>
        <PasswordForm managed={settings.data?.password_managed ?? false} />
      </section>
      <ConfirmDialog
        open={target !== null}
        title={`Revoke ${target?.name ?? ""}?`}
        body={`${target?.name ?? "This device"} loses access at its next request. Sync on that device stops until you link it again.`}
        confirmLabel="Revoke device"
        pending={revoke.isPending}
        error={revoke.isError ? "Could not revoke this device. Try again." : null}
        onConfirm={() => target && revoke.mutate(target)}
        onCancel={close}
      />
    </main>
  );
}
