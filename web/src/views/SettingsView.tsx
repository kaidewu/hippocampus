import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef, useState, useSyncExternalStore } from "react";
import { flushSync } from "react-dom";
import { ApiError } from "../api/client";
import { revokeDevice, settingsQueryOptions } from "../api/settings";
import { ConfirmDialog } from "../components/ConfirmDialog";
import { DataRegion } from "../components/DataRegion";
import { DeviceTable } from "../components/DeviceTable";
import { PasswordForm } from "../components/PasswordForm";
import { Skeleton } from "../components/Skeleton";
import { PALETTES, setPalette, storedPalette, subscribeAppearance, type Palette } from "../lib/appearance";
import type { DeviceStatus } from "../types/api";

const NAME: Record<Palette, string> = { synapse: "Synapse", grove: "Grove", echo: "Echo", tide: "Tide", graphite: "Graphite" };

export function SettingsView() {
  const palette = useSyncExternalStore(subscribeAppearance, storedPalette);
  const settings = useQuery(settingsQueryOptions());
  const queryClient = useQueryClient();
  const heading = useRef<HTMLHeadingElement>(null);
  const [target, setTarget] = useState<DeviceStatus | null>(null);
  const [revoked, setRevoked] = useState<string | null>(null);
  const revoke = useMutation({
    mutationFn: async (device: DeviceStatus) => {
      try {
        await revokeDevice(device.token_id);
      } catch (error) {
        // This route answers 409 only for already_revoked, which is what the owner asked for.
        if (!(error instanceof ApiError && error.status === 409)) throw error;
      }
    },
    onSuccess: async (_, device) => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ["settings"] }),
        queryClient.invalidateQueries({ queryKey: ["activity-facets"] }),
      ]);
      setRevoked(device.name);
    },
  });

  const close = () => {
    setTarget(null);
    revoke.reset();
  };

  // Skipped by TanStack Query after reset(), so a cancelled revoke never touches another dialog.
  const confirm = (device: DeviceStatus) =>
    revoke.mutate(device, {
      onSuccess: () => {
        // The page behind an open modal is inert: close it before moving focus.
        flushSync(() => setTarget(null));
        heading.current?.focus();
      },
    });

  return (
    <main className="container page">
      <h1>Settings</h1>
      <section className="settings-section" aria-labelledby="appearance-title">
        <h2 id="appearance-title">Appearance</h2>
        <fieldset className="palette-choices">
          <legend>Color theme</legend>
          {PALETTES.map((p) => (
            <label key={p}>
              <input type="radio" name="palette" value={p} checked={p === palette} onChange={() => setPalette(p)} />
              <span className="palette-sample" data-palette={p} aria-hidden="true"><i /><i /><i /></span>
              {NAME[p]}
            </label>
          ))}
        </fieldset>
      </section>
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
        {settings.isFetched ? (
          <PasswordForm managed={settings.data?.password_managed ?? false} />
        ) : (
          <Skeleton label="Loading password settings" />
        )}
      </section>
      <ConfirmDialog
        open={target !== null}
        title={`Revoke ${target?.name ?? ""}?`}
        body={`${target?.name ?? "This device"} loses access at its next request. Sync on that device stops until you link it again.`}
        confirmLabel="Revoke device"
        pending={revoke.isPending}
        error={revoke.isError ? "Could not revoke this device. Try again." : null}
        onConfirm={() => target && confirm(target)}
        onCancel={close}
      />
    </main>
  );
}
