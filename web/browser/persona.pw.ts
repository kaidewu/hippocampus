import { expect, test, type Page } from "@playwright/test";
import type { LibraryNode, ListPage, LivingPersona } from "../src/types/api.ts";

const CLIENT = "invented-client-".padEnd(64, "x");
const WORD = "vellumora".repeat(14).slice(0, 120);
const NAME = "Longinventedterm".repeat(5);

async function serveLong(page: Page) {
  await page.route("**/api/persona", (route) => {
    const sections: LivingPersona["sections"] = (["profile", "identity", "ideology_values", "tastes_likes", "dislikes_boundaries", "communication_patterns"] as const).map(
      (section, i) => ({ section, content: i === 4 ? null : `Invented line.\nSecond line with ${WORD}`, updated_by: CLIENT, updated_at: Date.UTC(2026, 2, 14, 9, 30) }),
    );
    return route.fulfill({ json: { sections } });
  });
  await page.route("**/api/library/nodes?*", (route) => {
    const items: LibraryNode[] = [{ handle: "n:long1", name: NAME, node_type: "Term", summary: WORD }];
    const json: ListPage<LibraryNode> = { items, total: 63, next: "at50", prev: null };
    return route.fulfill({ json });
  });
}

const background = (page: Page, name: string) =>
  page.getByRole("region", { name, exact: true }).evaluate((el) => getComputedStyle(el).backgroundColor);

test("wraps long values at 320px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await serveLong(page);
  await page.goto("/persona");
  await expect(page.getByRole("link", { name: NAME })).toHaveCount(2);
  await expect(page.getByRole("region", { name: "Identity", exact: true })).toBeVisible();
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(320);
});

test("sets the profile apart and keeps headings in forced colors", async ({ page }) => {
  await serveLong(page);
  await page.goto("/persona");
  await expect(page.getByRole("region", { name: "Identity", exact: true })).toBeVisible();
  expect(await background(page, "Profile")).not.toBe(await background(page, "Identity"));
  await page.emulateMedia({ forcedColors: "active" });
  await expect(page.getByRole("heading", { level: 2, name: "Profile" })).toBeVisible();
  await expect(page.getByRole("heading", { level: 2, name: "Context kept by agents" })).toBeVisible();
});
