import { expect, test as base, type Page } from "@playwright/test";
import { contrastRatio } from "../src/lib/contrast.ts";
import type { NodeDetail } from "../src/types/api.ts";
import { small } from "./fixture.ts";

const test = base.extend<{ errors: string[] }>({
  errors: [
    async ({ page }, run) => {
      const errors: string[] = [];
      page.on("pageerror", (e) => errors.push(e.message));
      await run(errors);
      expect(errors).toEqual([]);
    },
    { auto: true },
  ],
});

const article = `/nodes/${small().nodes[0]!.handle.slice(2)}`;
const DAY = "2026-12-31";
const NAMES = {
  short: "Call Bea",
  long: "Call Bea about the invented lantern inventory before the spring fair opens in Quorin",
  unbroken: "quorinlant".repeat(10),
};
// Both sides of each breakpoint that moves the header or the column.
const WIDTHS = [320, 384, 385, 624, 625, 640, 641, 895, 896, 960, 961, 1120, 1121];

async function open(page: Page, name: string, closed_on?: string) {
  await page.route(/\/api\/nodes\/[0-9a-z]+$/, async (route) => {
    const node = (await (await route.fetch()).json()) as NodeDetail;
    const json: NodeDetail = { ...node, name, node_type: "OpenThread", closed_on };
    await route.fulfill({ json });
  });
  await page.goto(article);
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  await expect(page.locator(".local-map")).toBeAttached();
  await page.evaluate(() => document.fonts.ready);
}

const header = (page: Page) =>
  page.evaluate(() => {
    const rect = (selector: string) => document.querySelector(selector)!.getBoundingClientRect().toJSON() as DOMRect;
    return {
      title: rect(".article-entry h1"),
      meta: rect(".article-kind"),
      type: rect(".article-kind > span:first-child"),
      label: rect(".article-state"),
      handle: rect(".article-handle"),
      // Chrome returns one rect per inline child, so lines are the distinct tops.
      labelLines: new Set([...document.querySelector(".article-state")!.getClientRects()].map((r) => Math.round(r.top))).size,
      scroll: document.body.scrollWidth,
      client: document.documentElement.clientWidth,
    };
  });

for (const [kind, name] of Object.entries(NAMES)) {
  test(`the header holds the closed label with a ${kind} name at every breakpoint`, async ({ page }) => {
    await open(page, name, DAY);
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 900 });
      const at = `${width}px`;
      const h = await header(page);
      expect(Math.abs(h.type.top - h.label.top), at).toBeLessThanOrEqual(1);
      expect(h.labelLines, at).toBe(1);
      if (width >= 384) expect(Math.abs(h.type.top - h.handle.top), at).toBeLessThanOrEqual(1);
      const apart = h.meta.top >= h.title.bottom - 0.5 || h.meta.left >= h.title.right - 0.5;
      expect(apart, at).toBe(true);
      expect(h.scroll, at).toBeLessThanOrEqual(h.client);
    }
  });
}

test("the closed label, type and handle read at 4.5:1 in every palette and mode", async ({ page }) => {
  await open(page, NAMES.short, DAY);
  const inks = () =>
    page.evaluate(() => {
      const context = document.createElement("canvas").getContext("2d", { willReadFrequently: true })!;
      const hex = (color: string) => {
        context.clearRect(0, 0, 1, 1);
        context.fillStyle = color;
        context.fillRect(0, 0, 1, 1);
        return "#" + [...context.getImageData(0, 0, 1, 1).data.slice(0, 3)].map((v) => v.toString(16).padStart(2, "0")).join("");
      };
      const paper = hex(getComputedStyle(document.body).backgroundColor);
      return [".article-state", ".article-kind > span:first-child", ".article-handle"].map(
        (selector) => [selector, hex(getComputedStyle(document.querySelector(selector)!).color), paper] as const,
      );
    });
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const palette of ["synapse", "grove", "echo", "tide", "graphite"]) {
      await page.evaluate(([p, s]) => Object.assign(document.documentElement.dataset, { palette: p, scheme: s }), [palette, scheme] as const);
      for (const [selector, ink, paper] of await inks()) {
        expect(contrastRatio(ink, paper), `${palette} ${scheme} ${selector} ${ink} ${paper}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  }
});

test("the closed label stays visible in forced colors and in both modes", async ({ page }, info) => {
  await open(page, NAMES.short, DAY);
  for (const width of [320, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme, forcedColors: "none" });
      await page.screenshot({ path: info.outputPath(`thread-${width}-${scheme}.png`) });
    }
  }
  await page.emulateMedia({ forcedColors: "active" });
  await expect(page.locator(".article-state")).toBeVisible();
  await expect(page.locator(".article-state")).toContainText("Closed");
});

test("an open thread has no closed label", async ({ page }) => {
  await open(page, NAMES.short);
  await expect(page.locator(".article-kind")).toContainText("Open thread");
  await expect(page.locator(".article-state")).toHaveCount(0);
});
