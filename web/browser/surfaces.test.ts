import { createMemoryHistory } from "@tanstack/react-router";
import { readdirSync, readFileSync } from "node:fs";
import { basename, join } from "node:path";
import { describe, expect, it } from "vitest";
import { createApp } from "../src/router.tsx";
import { OVERLAYS, SURFACES } from "./surfaces.ts";

const sources = readdirSync("src", { recursive: true, encoding: "utf8" })
  .filter((file) => /\.tsx?$/.test(file) && !/\.test\.tsx?$|test-setup\.ts$/.test(file))
  .map((file) => ({ name: basename(file).replace(/\.tsx?$/, ""), code: readFileSync(join("src", file), "utf8") }));

describe("privacy surfaces", () => {
  it("lists every route, and no route that is gone", () => {
    const { router } = createApp(createMemoryHistory());
    expect(Object.keys(router.routesByPath).sort()).toEqual(Object.keys(SURFACES).sort());
  });

  it("lists every component that draws over a page", () => {
    const overlay = /showModal|showPopover|popover=|aria-modal|createPortal|requestFullscreen|window\.open\b/;
    const found = sources.filter((s) => overlay.test(s.code)).map((s) => s.name);
    expect(found.sort()).toEqual([...OVERLAYS].sort());
  });

  it("gives every modal its own hide control", () => {
    const modal = sources.filter((s) => s.name !== "PrivacyScreen" && /showModal|aria-modal/.test(s.code));
    expect(modal.length).toBeGreaterThan(0);
    for (const { name, code } of modal) expect(code, name).toContain("<PrivacyButton");
  });

  it("keeps the tab title neutral", () => {
    expect(sources.filter((s) => /document\.title/.test(s.code))).toEqual([]);
    expect(readFileSync("index.html", "utf8")).toContain("<title>Hippocampus</title>");
  });
});
