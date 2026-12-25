import { expect, test, type Page } from "@playwright/test";
import type { ActivityEntry } from "../src/types/api.ts";

const LONG = "Unbroken".repeat(12);
const AT = Date.UTC(2026, 2, 14, 12, 0);

const entry = (i: number, name: string, over: Partial<ActivityEntry> = {}): ActivityEntry => ({
  at: AT - i * 3_600_000, device: "dev-one", client: null, entity: "node", op: "create", forgotten: false,
  subject: { kind: "node", node: { handle: `n:e${i}`, name, node_type: "Person" } }, ...over,
});

async function serve(page: Page, { name = "Invented", device = "Invented laptop", client = "" } = {}) {
  const requests: string[] = [];
  await page.route("**/api/**", (route) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/session") return route.fulfill({ json: { expires_in_secs: 3600 } });
    if (url.pathname === "/api/activity/facets") {
      return route.fulfill({ json: { devices: [{ id: "dev-one", name: device }], clients: client ? [client] : [] } });
    }
    if (url.pathname === "/api/activity") {
      requests.push(url.search);
      const at = Number(url.searchParams.get("before") ?? 0);
      const items = Array.from({ length: 40 }, (_, i) => entry(at * 40 + i, `${name} ${at * 40 + i}`, client ? { client } : {}));
      return route.fulfill({ json: { items, next: at < 2 ? String(at + 1) : null } });
    }
    const handle = `n:${url.pathname.split("/")[3]}`;
    if (url.pathname.endsWith("/documents")) return route.fulfill({ json: { items: [], total: 0, next: null, prev: null } });
    if (url.pathname.endsWith("/history")) return route.fulfill({ json: { items: [], next: null } });
    return route.fulfill({ json: { handle, name: "Invented page", node_type: "Person", summary: null, aliases: [], links: [], redirected_from: null } });
  });
  return requests;
}

test("Back from an entity restores scroll, filters and loaded pages", async ({ page }) => {
  const requests = await serve(page);
  await page.goto("/activity?op=create&device=dev-one");
  const more = page.getByRole("button", { name: "Show older changes" });
  await more.click();
  await expect(page.getByRole("link", { name: "Invented 40", exact: true })).toBeVisible();
  await more.click();
  const target = page.getByRole("link", { name: "Invented 100", exact: true });
  await target.scrollIntoViewIfNeeded();
  const before = await page.evaluate(() => window.scrollY);
  expect(requests).toHaveLength(3);
  await target.click();
  await expect(page.getByRole("heading", { level: 1, name: "Invented page" })).toBeVisible();
  await page.goBack();
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(before);
  await expect(page).toHaveURL(/\/activity\?op=create&device=dev-one$/);
  expect(requests).toHaveLength(3);
});

test("a typed date sends one request and stays in the field", async ({ page }) => {
  const requests = await serve(page);
  await page.goto("/activity");
  await expect(page.getByRole("link", { name: "Invented 0", exact: true })).toBeVisible();
  const from = page.getByLabel("From");
  await from.focus();
  // Day equals month: Chrome takes the segment order from the system, not from the page locale.
  await page.keyboard.type("03032026", { delay: 30 });
  await expect(from).toHaveValue("2026-03-03");
  await expect(page).toHaveURL(/from=2026-03-03/);
  await page.waitForTimeout(500);
  expect(requests).toHaveLength(2);
  await expect(from).toHaveValue("2026-03-03");
});

test("320px: long names, client and device do not scroll sideways", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await serve(page, { name: LONG, device: LONG, client: LONG });
  await page.goto("/activity?op=create&device=dev-one");
  await expect(page.getByRole("link", { name: `${LONG} 0`, exact: true })).toBeVisible();
  expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(320);
});
