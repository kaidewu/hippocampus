import { expect, test, type Page } from "@playwright/test";
import type { ConversationDetail, ConversationItem, TurnRole } from "../src/types/api.ts";

const LONG = "Unbroken".repeat(12);
const id = (i: number) => `0b8f1c7e-1111-4222-8333-${String(i).padStart(12, "0")}`;
const item = (i: number, title = `Invented talk ${i}`): ConversationItem =>
  ({ id: id(i), external_id: `session-${i}`, title, client: "invented-cc", project: null, started_at: null, ended_at: null, msg_count: 3 });

const turn = (role: TurnRole, text: string) => ({ role, at: "2026-03-14T09:30:00", subagent: false, blocks: [{ type: "text" as const, text }] });
const detail: ConversationDetail = {
  ...item(1, LONG),
  external_id: LONG,
  project: LONG,
  transcript: {
    preamble: "",
    turns: [
      turn("user", "How tall should the invented shed be?\n\nIt has to hold two kilns."),
      {
        ...turn("assistant", "About two metres, with a vent above each kiln."),
        blocks: [
          { type: "thinking", text: "Invented reasoning about height." },
          { type: "text", text: "About two metres, with a vent above each kiln." },
          { type: "tool_call", name: "mcp__invented__".padEnd(64, "x"), input: LONG },
          { type: "tool_result", output: LONG },
        ],
      },
      turn("system", "Invented system notice."),
      turn("tool", "Invented tool output."),
    ],
  },
};

async function serve(page: Page, items: ConversationItem[]) {
  await page.route("**/api/conversations**", (route) => {
    const { pathname } = new URL(route.request().url());
    return route.fulfill({
      json: pathname === "/api/conversations" ? { items, total: items.length, next: null, prev: null } : detail,
    });
  });
}

const openFolds = (page: Page) =>
  page.locator("details").evaluateAll((all) => all.forEach((d) => d.setAttribute("open", "")));

test("320px: long names, a long tool name and open folds do not scroll sideways", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await serve(page, [item(1, LONG)]);
  await page.goto(`/conversations/${id(1)}`);
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  await openFolds(page);
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(320);
});

test("speakers differ by surface, and by heading in forced colors", async ({ page }) => {
  await serve(page, []);
  await page.goto(`/conversations/${id(1)}`);
  const background = (name: RegExp) =>
    page.getByRole("article", { name }).evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await background(/^You/)).not.toBe(await background(/^Assistant/));
  await page.emulateMedia({ forcedColors: "active" });
  await expect(page.getByRole("heading", { name: /^You/ })).toBeVisible();
  await expect(page.getByRole("heading", { name: /^Assistant/ })).toBeVisible();
});

test("a row far down opens at the top and Back returns to it", async ({ page }) => {
  await serve(page, Array.from({ length: 50 }, (_, i) => item(i + 1)));
  await page.goto("/conversations");
  const row = page.getByRole("link", { name: "Invented talk 48" });
  await row.scrollIntoViewIfNeeded();
  const before = await page.evaluate(() => window.scrollY);
  expect(before).toBeGreaterThan(0);
  await row.click();
  await expect(page.locator(".transcript")).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(0);
  await page.goBack();
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(before);
});
