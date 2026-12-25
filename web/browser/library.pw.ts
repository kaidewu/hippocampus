import { expect, test as base, type Locator, type Page } from "@playwright/test";
import { dense } from "./fixture.ts";

/** Library requests, with their query. Every test also fails on any page error. */
const test = base.extend<{ api: string[] }>({
  api: [
    async ({ page }, run) => {
      const errors: string[] = [];
      const api: string[] = [];
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("request", (r) => {
        const { pathname, search } = new URL(r.url());
        if (pathname.startsWith("/api/library/")) api.push(pathname + search);
      });
      await run(api);
      expect(errors).toEqual([]);
    },
    { auto: true },
  ],
});

const byName = dense().nodes.map((n) => n.name).sort((a, b) => (a.toLowerCase() < b.toLowerCase() ? -1 : 1));
const pageOfNames = (n: number) => byName.slice((n - 1) * 50, n * 50);

const names = (page: Page) => page.locator(".data-table .result-title");
const heading = (page: Page) => page.getByRole("heading", { level: 1, name: "Index" });
const pager = (page: Page) => page.getByRole("navigation", { name: "Pagination" });
const link = (page: Page, name: "Next" | "Previous") => pager(page).getByRole("link", { name });
const scrollY = (page: Page) => page.evaluate(() => window.scrollY);

test("paging keeps order, and Back from an article restores the page and scroll", async ({ page }) => {
  await page.goto("/library");
  await expect(names(page)).toHaveText(pageOfNames(1));
  await link(page, "Next").click();
  await expect(names(page)).toHaveText(pageOfNames(2));
  await link(page, "Next").click();
  await expect(names(page)).toHaveText(pageOfNames(3));
  const url = page.url();

  await page.evaluate(() => window.scrollTo(0, 1200));
  // A row already in view, so the click itself does not scroll.
  const row = names(page).nth(await names(page).evaluateAll((all) => all.findIndex((a) => a.getBoundingClientRect().top > 200)));
  const name = await row.innerText();
  const before = await scrollY(page);
  expect(before).toBe(1200);
  await row.click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();

  await page.goBack();
  await expect(page).toHaveURL(url);
  await expect(names(page)).toHaveText(pageOfNames(3));
  await expect.poll(() => scrollY(page)).toBe(before);
  await expect(heading(page)).not.toBeFocused();

  await link(page, "Previous").click();
  await expect(names(page)).toHaveText(pageOfNames(2));
  await link(page, "Previous").click();
  await expect(names(page)).toHaveText(pageOfNames(1));
  await expect(link(page, "Previous")).toHaveCount(0);
});

test("keyboard Next focuses the heading at the top of the page", async ({ page }) => {
  await page.goto("/library");
  await expect(names(page)).toHaveText(pageOfNames(1));
  await link(page, "Next").focus();
  await page.keyboard.press("Enter");
  await expect(names(page)).toHaveText(pageOfNames(2));
  await expect(heading(page)).toBeFocused();
  await expect(heading(page)).toBeInViewport();
  expect(await scrollY(page)).toBe(0);
  await expectHugged(heading(page));
  await expect(heading(page)).toHaveCSS("outline-offset", "4px");
});

async function expectHugged(h1: Locator) {
  const [box, text] = await h1.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    return [el.getBoundingClientRect().width, range.getBoundingClientRect().width];
  });
  expect(Math.abs(box! - text!)).toBeLessThanOrEqual(1);
}

test("the Search heading is as wide as its text", async ({ page }) => {
  await page.goto("/search?q=quor");
  await expectHugged(page.getByRole("heading", { level: 1 }));
});

test("a long unbroken heading stays inside a 320px page", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await page.goto("/library");
  await expect(names(page).first()).toBeVisible();
  const right = await heading(page).evaluate((el) => {
    el.textContent = "Quorvel".repeat(20);
    return el.getBoundingClientRect().right;
  });
  expect(right).toBeLessThanOrEqual(320);
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(320);
});

/** The segment order follows the browser's own locale, which `locale` does not change. */
async function dayFirst(page: Page) {
  await page.evaluate(() => document.body.append(Object.assign(document.createElement("input"), { type: "date", id: "probe" })));
  const probe = page.locator("#probe");
  await probe.focus();
  await page.keyboard.type("01022000");
  const value = await probe.inputValue();
  await probe.evaluate((el) => el.remove());
  expect(["2000-01-02", "2000-02-01"]).toContain(value);
  return value === "2000-02-01";
}

test("a date typed in From sends one request", async ({ page, api }) => {
  await page.goto("/library?view=documents");
  await expect(names(page)).toHaveCount(3);
  const keys = (await dayFirst(page)) ? "1403" : "0314";
  const from = page.getByLabel("From");
  await from.focus();
  const sent = api.length;
  await page.keyboard.type(`${keys}2026`);
  await expect(page).toHaveURL("/library?from=2026-03-14&view=documents");
  await expect(from).toHaveValue("2026-03-14");
  await expect(names(page)).toHaveCount(1);
  await page.waitForTimeout(400);
  expect(api.slice(sent)).toEqual(["/api/library/documents?from=2026-03-14"]);
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("only the current section looks selected", async ({ page }) => {
  const section = (name: string) => page.getByRole("navigation", { name: "Index sections" }).getByRole("link", { name });
  for (const path of ["/library?view=documents", "/library?view=documents&author=user"]) {
    await page.goto(path);
    await expect(section("Documents")).toHaveAttribute("aria-current", "page");
    await expect(section("Documents")).toHaveCSS("font-weight", "600");
    await expect(section("Pages")).not.toHaveAttribute("aria-current");
    await expect(section("Pages")).toHaveCSS("font-weight", "400");
  }
});

test("neither list scrolls sideways at 320px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  for (const path of ["/library", "/library?view=documents"]) {
    await page.goto(path);
    await expect(names(page).first()).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBe(0);
  }
});
