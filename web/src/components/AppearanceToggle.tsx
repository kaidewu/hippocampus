import { useSyncExternalStore } from "react";
import { nextMode, setMode, storedMode, subscribeAppearance, type Mode } from "../lib/appearance";

const LABEL: Record<Mode, string> = { system: "System", light: "Light", dark: "Dark" };

function Icon({ mode }: { mode: Mode }) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      {mode === "light" && (
        <g data-mode="light">
          <circle cx="12" cy="12" r="4" />
          <path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5" />
        </g>
      )}
      {mode === "dark" && (
        <g data-mode="dark">
          <path d="M20.8 14.4A9.2 9.2 0 0 1 9.6 3.2 9.1 9.1 0 1 0 20.8 14.4Z" />
        </g>
      )}
      {mode === "system" && (
        <g data-mode="system">
          <rect x="2" y="4" width="20" height="13" rx="2" />
          <path d="M12 17v4m-4 0h8" />
        </g>
      )}
    </svg>
  );
}

export function AppearanceToggle() {
  const mode = useSyncExternalStore(subscribeAppearance, storedMode);
  const next = nextMode(mode);
  const label = `Appearance: ${LABEL[mode]}. Switch to ${LABEL[next]}`;
  return (
    <button type="button" aria-label={label} title={label} onClick={() => setMode(next)}>
      <Icon mode={mode} />
    </button>
  );
}
