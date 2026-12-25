import { expect, test, type Page } from "@playwright/test";
import type { LibraryDoc, ListPage, SearchNode } from "../src/types/api.ts";

const WORD = "vellumora".repeat(14).slice(0, 120);

async function serveExamples(page: Page) {
  await page.route(/\/api\/nodes\/[0-9a-z]+\/documents$/, (route) => {
    const items: LibraryDoc[] = [
      { handle: "d:q7m2ka", date: "2026-03-14", kind: "journal", author: "user", client: "notes-app", lang: "en", preview: "The quorin lantern stayed lit while the orchard went quiet." },
      { handle: "d:h4t9wd", date: "2026-02-02", kind: "analysis", author: "agent", client: "invented-assistant", lang: "en", preview: "Summary of the quorin evenings." },
    ];
    const json: ListPage<LibraryDoc> = { items, total: 2, next: null, prev: null };
    return route.fulfill({ json });
  });
}

const toggles = (page: Page) => page.getByRole("button", { name: /^Related pages and examples/ });
const scrollY = (page: Page) => page.evaluate(() => Math.round(window.scrollY));
const field = (page: Page) => page.getByRole("textbox", { name: "Find a term or alias" });
const examples = (page: Page) => page.getByRole("region", { name: "Documented examples" });

test("returns from a source to the same scroll and open entry", async ({ page }) => {
  await serveExamples(page);
  await page.goto("/dictionary");
  const button = toggles(page).nth(12);
  await button.scrollIntoViewIfNeeded();
  await button.click();
  await expect(examples(page).getByRole("figure")).toHaveCount(2);
  const source = examples(page).getByRole("link", { name: "2026-03-14 Journal" });
  await source.scrollIntoViewIfNeeded();
  const before = await scrollY(page);
  expect(before).toBeGreaterThan(0);
  await source.click();
  await expect(page).toHaveURL(/\/docs\/q7m2ka/);
  await page.goBack();
  await expect(button).toHaveAttribute("aria-expanded", "true");
  await expect.poll(async () => Math.abs((await scrollY(page)) - before)).toBeLessThanOrEqual(2);
});

test("keeps the scroll when an entry opens", async ({ page }) => {
  await serveExamples(page);
  await page.goto("/dictionary");
  const button = toggles(page).nth(12);
  await button.scrollIntoViewIfNeeded();
  const before = await scrollY(page);
  await button.click();
  await expect(examples(page)).toBeVisible();
  expect(await scrollY(page)).toBeGreaterThanOrEqual(before);
});

test("keeps the clicked button in view when an entry above closes", async ({ page }) => {
  await serveExamples(page);
  await page.setViewportSize({ width: 1440, height: 500 });
  await page.goto("/dictionary");
  await toggles(page).nth(0).click();
  await expect(examples(page).getByRole("figure")).toHaveCount(2);
  const later = toggles(page).nth(1);
  await later.scrollIntoViewIfNeeded();
  await later.click();
  await expect(later).toHaveAttribute("aria-expanded", "true");
  await expect(later).toBeInViewport({ ratio: 1 });
});

test("works from the keyboard alone", async ({ page }) => {
  await serveExamples(page);
  await page.goto("/dictionary");
  await expect(toggles(page).first()).toBeVisible();
  await field(page).focus();
  await page.keyboard.type("little");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/dictionary\?q=little$/);
  await expect(field(page)).toBeFocused();
  await expect(page.getByRole("status").filter({ hasText: "matches" })).toBeVisible();
  const button = toggles(page).first();
  for (let i = 0; i < 8 && !(await button.evaluate((el) => el === document.activeElement)); i++) await page.keyboard.press("Tab");
  await expect(button).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(button).toHaveAttribute("aria-expanded", "true");
  const source = examples(page).getByRole("link", { name: "2026-03-14 Journal" });
  await source.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/docs\/q7m2ka/);
  await page.goBack();
  await expect(toggles(page).first()).toHaveAttribute("aria-expanded", "true");
});

test("wraps long values at 320px with 44px targets", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await serveExamples(page);
  await page.route("**/api/dictionary", (route) => {
    const items: SearchNode[] = [{ handle: "n:long1", name: "Longinventedterm".repeat(5), node_type: "Term", aliases: [WORD, "Sprig"], summary: WORD }];
    const json: ListPage<SearchNode> = { items, total: 1, next: null, prev: null };
    return route.fulfill({ json });
  });
  await page.goto("/dictionary?entry=long1");
  await expect(examples(page).getByRole("figure")).toHaveCount(2);
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(320);
  const targets = page.getByRole("main").locator("a, button, input");
  for (const target of await targets.all()) {
    const box = (await target.boundingBox())!;
    expect(box.height, await target.innerText()).toBeGreaterThanOrEqual(43.9);
  }
});

test("keeps headings and labels in forced colors", async ({ page }) => {
  await page.emulateMedia({ forcedColors: "active" });
  await serveExamples(page);
  await page.goto("/dictionary");
  await toggles(page).first().click();
  await expect(page.getByRole("heading", { level: 1, name: "Personal Dictionary" })).toBeVisible();
  await expect(page.getByText("Find a term or alias")).toBeVisible();
  await expect(page.getByRole("heading", { level: 3, name: "Related pages" })).toBeVisible();
  await expect(page.getByRole("heading", { level: 3, name: "Documented examples" })).toBeVisible();
});
