import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  MODES,
  PALETTES,
  applyAppearance,
  nextMode,
  setMode,
  setPalette,
  startAppearance,
  storedMode,
  storedPalette,
  subscribeAppearance,
} from "./appearance";

const html = document.documentElement;
let osDark = false;
let listeners: Array<() => void> = [];

function stubOs(dark: boolean) {
  osDark = dark;
  listeners = [];
  vi.stubGlobal("matchMedia", () => ({
    get matches() {
      return osDark;
    },
    addEventListener: (_: string, cb: () => void) => listeners.push(cb),
    removeEventListener: () => {},
  }));
}
function flipOs(dark: boolean) {
  osDark = dark;
  for (const cb of listeners) cb();
}

beforeEach(() => stubOs(false));
afterEach(() => vi.unstubAllGlobals());

describe("reads", () => {
  it("defaults on empty storage and follows the OS", () => {
    expect(storedPalette()).toBe("synapse");
    expect(storedMode()).toBe("system");
    applyAppearance();
    expect(html.dataset.scheme).toBe("light");
    stubOs(true);
    applyAppearance();
    expect(html.dataset.scheme).toBe("dark");
  });

  it.each(["wiki", "light dark", ""])("invalid stored value %j reads as default", (v) => {
    localStorage.setItem("hippocampus-palette", v);
    localStorage.setItem("hippocampus-mode", v);
    expect(storedPalette()).toBe("synapse");
    expect(storedMode()).toBe("system");
  });

  it("nextMode cycles system, light, dark", () => {
    expect(nextMode("system")).toBe("light");
    expect(nextMode("light")).toBe("dark");
    expect(nextMode("dark")).toBe("system");
  });
});

describe("writes", () => {
  it("stores explicit modes and removes the key for system", () => {
    setMode("dark");
    expect(localStorage.getItem("hippocampus-mode")).toBe("dark");
    setMode("system");
    expect(localStorage.getItem("hippocampus-mode")).toBeNull();
  });

  it("setPalette stores and applies", () => {
    setPalette("echo");
    expect(localStorage.getItem("hippocampus-palette")).toBe("echo");
    expect(html.dataset.palette).toBe("echo");
  });

  it("subscribers see the new attributes already applied", () => {
    const seen: Array<string | undefined> = [];
    const off = subscribeAppearance(() => seen.push(html.dataset.scheme));
    setMode("dark");
    off();
    setMode("light");
    expect(seen).toEqual(["dark"]);
  });

  it("storage failures give defaults and still apply", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("denied");
    });
    expect(storedPalette()).toBe("synapse");
    expect(storedMode()).toBe("system");
    expect(() => setPalette("tide")).not.toThrow();
    vi.restoreAllMocks();
    expect(html.dataset.palette).toBe("synapse");
  });
});

describe("watching", () => {
  it("system follows OS changes, explicit modes ignore them", () => {
    startAppearance();
    flipOs(true);
    expect(html.dataset.scheme).toBe("dark");
    flipOs(false);
    expect(html.dataset.scheme).toBe("light");
    setMode("light");
    flipOs(true);
    expect(html.dataset.scheme).toBe("light");
    expect(localStorage.getItem("hippocampus-mode")).toBe("light");
    setMode("dark");
    flipOs(false);
    expect(html.dataset.scheme).toBe("dark");
    expect(localStorage.getItem("hippocampus-mode")).toBe("dark");
  });

  it("storage event from another tab re-applies", () => {
    startAppearance();
    localStorage.setItem("hippocampus-palette", "tide");
    window.dispatchEvent(new StorageEvent("storage", { key: "hippocampus-palette" }));
    expect(html.dataset.palette).toBe("tide");
  });
});

describe("boot script parity", () => {
  const boot = readFileSync("public/appearance.js", "utf8");
  const palettes = [...PALETTES, "bogus", null];
  const modes = [...MODES, "bogus"];

  it.each(palettes.flatMap((p) => modes.flatMap((m) => [false, true].map((os) => [p, m, os] as const))))(
    "palette %s mode %s os-dark %s",
    (p, m, os) => {
      stubOs(os);
      localStorage.clear();
      if (p) localStorage.setItem("hippocampus-palette", p);
      if (m !== "system") localStorage.setItem("hippocampus-mode", m);
      applyAppearance();
      const expected = [html.dataset.palette, html.dataset.scheme];
      html.removeAttribute("data-palette");
      html.removeAttribute("data-scheme");
      new Function(boot)();
      expect([html.dataset.palette, html.dataset.scheme]).toEqual(expected);
    },
  );
});
