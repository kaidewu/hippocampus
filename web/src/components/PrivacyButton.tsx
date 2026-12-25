import { conceal } from "../lib/privacy";

const SHORTCUT = `${/Mac|iPhone|iPad/.test(navigator.platform) ? "Option" : "Alt"}+Shift+H`;

export function PrivacyButton() {
  return (
    <button
      type="button"
      className="privacy-button"
      aria-label="Hide the wiki"
      title={`Hide the wiki (${SHORTCUT})`}
      aria-keyshortcuts="Alt+Shift+H"
      onMouseDown={(e) => e.preventDefault()}
      onClick={conceal}
    >
      <svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">
        <path d="M3 12s3-6 9-6 9 6 9 6-3 6-9 6-9-6-9-6Z" />
        <circle cx="12" cy="12" r="2.5" />
        <path d="M4 4l16 16" />
      </svg>
    </button>
  );
}
