import { expect, test, type Locator, type Page } from "@playwright/test";
import { contrastRatio } from "../src/lib/contrast.ts";
import { answer, dense } from "./fixture.ts";

const data = dense();
// A page with few links, so Tab reaches its timeline link quickly.
const article = data.nodes.find((n) => n.degree === 1 && n.node_type !== "Person")!;
const key = article.handle.slice(2);
const person = data.nodes.find((n) => n.node_type === "Person")!;
const chosen = person.handle.slice(2);

const where = (page: Page) => page.evaluate(() => location.pathname + location.search);
const scrollY = (page: Page) => page.evaluate(() => Math.round(window.scrollY));
const heading = (page: Page, name: string) => page.getByRole("heading", { level: 2, name });
const zoom = (page: Page, name: string | RegExp) => page.getByRole("main").getByRole("link", { name });
const select = (page: Page) => page.getByRole("combobox", { name: "Person" });
const entries = (page: Page) => page.locator(".timeline-source");
const path = (page: Page) => page.getByRole("navigation", { name: "Timeline zoom" });
const MONTH = `/timeline?node=${key}&period=2025-03&person=${chosen}`;

async function tabTo(page: Page, target: Locator, key = "Tab") {
  await expect(target).toBeVisible();
  for (let i = 0; i < 120; i++) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press(key);
  }
  await expect(target).toBeFocused();
}

test("returns from a source to the same place, from an article", async ({ page }) => {
  await page.goto(`/nodes/${key}`);
  await page.getByRole("link", { name: "View timeline" }).click();
  await zoom(page, /^2025, \d+ memories$/).click();
  await zoom(page, /^March 2025, \d+ memories$/).click();
  await select(page).selectOption(chosen);
  const source = entries(page).nth(20);
  await source.scrollIntoViewIfNeeded();
  const [before, address] = [await scrollY(page), await where(page)];
  expect(before).toBeGreaterThan(0);
  await source.click();
  await expect(page).toHaveURL(/\/docs\//);
  await page.goBack();
  await expect(select(page)).toHaveValue(chosen);
  await expect(heading(page, "March 2025")).toBeVisible();
  expect(await where(page)).toBe(address);
  await expect.poll(async () => Math.abs((await scrollY(page)) - before)).toBeLessThanOrEqual(2);
});

test("goes down, filters, opens a source and comes back by keyboard alone", async ({ page }) => {
  await page.goto(`/nodes/${key}`);
  const enter = async (target: Locator) => {
    await tabTo(page, target);
    await page.keyboard.press("Enter");
  };
  await enter(page.getByRole("link", { name: "View timeline" }));
  await enter(zoom(page, /^2025, \d+ memories$/));
  await expect(heading(page, "2025")).toBeFocused();
  await enter(zoom(page, /^March 2025, \d+ memories$/));
  await expect(heading(page, "March 2025")).toBeFocused();
  await tabTo(page, select(page), "Shift+Tab");
  // Type-ahead changes a closed select on every platform; arrow keys open it on macOS.
  await page.keyboard.type(person.name);
  await expect(page).toHaveURL(/person=/);
  const address = await where(page);
  await enter(entries(page).first());
  await expect(page).toHaveURL(/\/docs\//);
  await page.goBack();
  await expect(heading(page, "March 2025")).toBeVisible();
  expect(await where(page)).toBe(address);
  await enter(path(page).getByRole("link", { name: "All years" }));
  await expect(heading(page, "All years")).toBeFocused();
});

test("is hidden whole and restored with its filters, scroll and focus", async ({ page }) => {
  await page.goto(MONTH);
  await expect(select(page)).toHaveValue(chosen);
  const source = entries(page).nth(20);
  await source.focus();
  const [before, address] = [await scrollY(page), await where(page)];
  expect(before).toBeGreaterThan(0);
  await page.keyboard.press("Alt+Shift+KeyH");
  await expect(page.getByRole("dialog", { name: "The wiki is hidden" })).toBeVisible();
  expect(await where(page)).toBe("/");
  const tree = await page.locator("body").ariaSnapshot();
  for (const secret of [article.name, person.name, "quorin", "harbour wall", "notes-app", "March 2025"]) expect(tree).not.toContain(secret);
  await page.getByRole("button", { name: "Show the wiki" }).click();
  await expect(source).toBeFocused();
  await expect(select(page)).toHaveValue(chosen);
  expect(await where(page)).toBe(address);
  expect(Math.abs((await scrollY(page)) - before)).toBeLessThanOrEqual(2);
});

const LONG = "Vellumora".repeat(14).slice(0, 120);

async function serveLong(page: Page) {
  await page.route("**/api/**", (route) => {
    const url = new URL(route.request().url());
    let body = answer(data, url.pathname, url.searchParams) as Record<string, unknown> | undefined;
    if (url.pathname === `/api/nodes/${key}`) body = { ...body, name: LONG };
    if (url.pathname === "/api/timeline/choices") body = { pages: [{ handle: person.handle, name: LONG, node_type: "Person" }] };
    if (url.pathname === "/api/timeline/memories") {
      body = { ...body, items: (body!.items as object[]).map((m) => ({ ...m, preview: LONG, client: LONG })) };
    }
    return body === undefined ? route.fulfill({ status: 404, json: { error: "not found" } }) : route.fulfill({ json: body });
  });
}

const sideways = (page: Page) => page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
const targets = (page: Page) =>
  page.locator("main").locator("a, button, select").evaluateAll((all) =>
    all.map((el) => [el.textContent?.slice(0, 30) ?? el.tagName, el.getBoundingClientRect()] as const)
      .filter(([, box]) => box.width < 43.5 || box.height < 43.5).map(([name]) => name));

for (const width of [320, 1440]) {
  test(`fits ${width}px with long names, 44px targets and a free zoom path`, async ({ page }, info) => {
    await page.setViewportSize({ width, height: 800 });
    await serveLong(page);
    for (const [name, url] of [["years", `/timeline?node=${key}`], ["months", `/timeline?node=${key}&year=2025`], ["month", MONTH]] as const) {
      await page.goto(url);
      await expect(page.locator(".timeline-periods a, .timeline-source").first()).toBeVisible();
      await expect(zoom(page, LONG)).toBeVisible();
      expect(await sideways(page), name).toBeLessThanOrEqual(0);
      expect(await targets(page), name).toEqual([]);
      const control = (await page.getByRole("button", { name: "Hide the wiki" }).last().boundingBox())!;
      for (const step of await path(page).locator("li > *").all()) {
        const box = (await step.boundingBox())!;
        const apart = box.x >= control.x + control.width || box.x + box.width <= control.x || box.y >= control.y + control.height || box.y + box.height <= control.y;
        expect(apart, name).toBe(true);
      }
      await info.attach(`${name}-${width}`, { body: await page.screenshot({ fullPage: false }), contentType: "image/png" });
    }
  });
}

const rgb = (color: string) => `#${color.match(/\d+/g)!.slice(0, 3).map((n) => Number(n).toString(16).padStart(2, "0")).join("")}`;

for (const [name, media] of [["dark", { colorScheme: "dark" }], ["forced colors", { forcedColors: "active" }]] as const) {
  test(`keeps text and focus visible in ${name}`, async ({ page }) => {
    await page.emulateMedia(media);
    await page.goto(MONTH);
    const paper = rgb(await page.evaluate(() => getComputedStyle(document.body).backgroundColor));
    for (const text of [".timeline-excerpt", ".timeline-source", ".timeline-day h3", ".timeline-path [aria-current]"]) {
      const color = rgb(await page.locator(text).first().evaluate((el) => getComputedStyle(el).color));
      expect(contrastRatio(color, paper), text).toBeGreaterThanOrEqual(4.5);
    }
    await tabTo(page, entries(page).first());
    const outline = await entries(page).first().evaluate((el) => {
      const s = getComputedStyle(el);
      return { style: s.outlineStyle, width: parseFloat(s.outlineWidth), color: s.outlineColor };
    });
    expect(outline.style).not.toBe("none");
    expect(outline.width).toBeGreaterThan(0);
    expect(contrastRatio(rgb(outline.color), paper)).toBeGreaterThanOrEqual(3);
  });
}
