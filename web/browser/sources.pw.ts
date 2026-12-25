import { expect, test as base, type Page } from "@playwright/test";
import type { Author, DocumentDetail, LibraryDoc, ListPage } from "../src/types/api.ts";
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

const target = small().nodes[0]!;
const article = `/nodes/${target.handle.slice(2)}`;
const CLIENT = "invented-assistant-with-a-rather-long-client-name-for-wrapping";

const doc = (i: number, author: Author, preview: string): LibraryDoc => ({
  handle: `d:${author}${i}`, date: "2026-03-14", kind: "journal", author, client: author === "agent" ? CLIENT : "notes-app", lang: "en", preview,
});

async function serve(page: Page, docs: LibraryDoc[]) {
  await page.route("**/api/nodes/*/documents?*", (route) => {
    const author = new URL(route.request().url()).searchParams.get("author");
    const items = docs.filter((d) => d.author === author);
    const json: ListPage<LibraryDoc> = { items, total: items.length, next: null, prev: null };
    return route.fulfill({ json });
  });
  await page.route("**/api/docs/*", (route) => {
    const handle = `d:${new URL(route.request().url()).pathname.split("/").pop()}`;
    const { preview, ...meta } = docs.find((d) => d.handle === handle)!;
    const json: DocumentDetail = { ...meta, text: `${preview}\n\n`.repeat(200), nodes: [], original: null, occurred_at: "2026-03-14", saved_at: 0 };
    return route.fulfill({ json });
  });
}

const mine = (page: Page) => page.getByRole("region", { name: "In my words" });
const agents = (page: Page) => page.getByRole("region", { name: "From agents" });
const scrollY = (page: Page) => page.evaluate(() => window.scrollY);
const bodyWidth = (page: Page) => page.evaluate(() => document.body.scrollWidth);

const MIXED = [
  doc(1, "user", "The quorin lantern stayed lit while the orchard went quiet."),
  doc(2, "user", ""),
  doc(1, "agent", "Summary of the quorin evenings: the lantern and the orchard appear together."),
];

test("a long reader starts at the top and Back returns to the same excerpt", async ({ page }) => {
  await serve(page, Array.from({ length: 50 }, (_, i) => doc(i, "user", `Invented quorin excerpt number ${i}.`)));
  await page.goto(article);
  await expect(mine(page).locator("blockquote")).toHaveCount(50);
  await page.waitForLoadState("networkidle");
  const link = mine(page).getByRole("link").nth(30);
  await link.evaluate((el) => el.scrollIntoView({ block: "center" }));
  const before = await scrollY(page);
  expect(before).toBeGreaterThan(1000);
  await link.click();
  await expect(page.getByRole("article")).toContainText("excerpt number 30.");
  expect(await scrollY(page)).toBe(0);
  await page.goBack();
  await expect(mine(page).locator("blockquote")).toHaveCount(50);
  await expect.poll(() => scrollY(page)).toBe(before);
});

test("the sections differ in surface and font, and keep their words in forced colors", async ({ page }) => {
  await serve(page, MIXED);
  await page.goto(article);
  const list = (region: ReturnType<typeof mine>) => region.getByRole("list");
  const style = (selector: ReturnType<typeof mine>, prop: "backgroundColor" | "fontFamily") =>
    selector.evaluate((el, p) => getComputedStyle(el)[p], prop);
  await expect(agents(page).locator("blockquote")).toBeVisible();
  expect(await style(list(mine(page)), "backgroundColor")).not.toBe(await style(list(agents(page)), "backgroundColor"));
  expect(await style(mine(page).locator("blockquote"), "fontFamily")).not.toBe(await style(agents(page).locator("blockquote"), "fontFamily"));
  await page.emulateMedia({ forcedColors: "active" });
  await expect(page.getByRole("heading", { name: "In my words" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "From agents" })).toBeVisible();
  await expect(agents(page).getByText("Written by an agent", { exact: true })).toBeVisible();
});

test("nothing scrolls sideways at 320px", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  const long = "quorinlantern".repeat(10).slice(0, 120);
  await serve(page, [doc(1, "user", long), doc(1, "agent", long)]);
  await page.goto(article);
  await expect(agents(page).locator("blockquote")).toBeVisible();
  await expect(mine(page).locator("blockquote")).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  expect(await bodyWidth(page)).toBeLessThanOrEqual(320);
  await agents(page).getByRole("link").click();
  await expect(page.getByText(`Saved from ${CLIENT}`)).toBeVisible();
  expect(await bodyWidth(page)).toBeLessThanOrEqual(320);
});
