export const PALETTES = ["synapse", "grove", "echo", "tide", "graphite"] as const;
export const MODES = ["system", "light", "dark"] as const;
export type Palette = (typeof PALETTES)[number];
export type Mode = (typeof MODES)[number];

const PALETTE_KEY = "hippocampus-palette";
const MODE_KEY = "hippocampus-mode";
const EVENT = "hippocampus-appearance";
const DARK_QUERY = "(prefers-color-scheme: dark)";

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function storedPalette(): Palette {
  const v = read(PALETTE_KEY);
  return PALETTES.find((p) => p === v) ?? "synapse";
}

export function storedMode(): Mode {
  const v = read(MODE_KEY);
  return v === "light" || v === "dark" ? v : "system";
}

export function nextMode(mode: Mode): Mode {
  return MODES[(MODES.indexOf(mode) + 1) % MODES.length] ?? "system";
}

export function applyAppearance(): void {
  const mode = storedMode();
  const dark = mode === "dark" || (mode === "system" && !!window.matchMedia?.(DARK_QUERY).matches);
  const root = document.documentElement;
  root.dataset.palette = storedPalette();
  root.dataset.scheme = dark ? "dark" : "light";
  document
    .querySelector('meta[name="color-scheme"]')
    ?.setAttribute("content", mode === "system" ? "light dark" : mode);
}

function commit(write: () => void): void {
  try {
    write();
  } catch {
    // storage unavailable: choice still applies to this load
  }
  applyAppearance();
  window.dispatchEvent(new Event(EVENT));
}

export function setPalette(p: Palette): void {
  commit(() => localStorage.setItem(PALETTE_KEY, p));
}

export function setMode(m: Mode): void {
  commit(() => (m === "system" ? localStorage.removeItem(MODE_KEY) : localStorage.setItem(MODE_KEY, m)));
}

export function subscribeAppearance(cb: () => void): () => void {
  window.addEventListener(EVENT, cb);
  window.addEventListener("storage", cb);
  return () => {
    window.removeEventListener(EVENT, cb);
    window.removeEventListener("storage", cb);
  };
}

export function startAppearance(): void {
  applyAppearance();
  window.matchMedia?.(DARK_QUERY).addEventListener("change", applyAppearance);
  window.addEventListener("storage", applyAppearance);
}
