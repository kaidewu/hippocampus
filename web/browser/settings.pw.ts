import { expect, test, type Page } from "@playwright/test";
import type { DeviceStatus } from "../src/types/api.ts";

const LONG = "Unbroken".repeat(12);
const dev = (id: string, name: string, revoked = false): DeviceStatus => ({
  token_id: id, name, created_at: Date.UTC(2026, 2, 1), revoked_at: revoked ? Date.UTC(2026, 2, 3) : null,
  last_seen_at: Date.UTC(2026, 2, 2), pull_cursor: 1240, device_id: "0193abcd-0000-7000-8000-000000000001",
});

async function serve(page: Page, devices: DeviceStatus[]) {
  await page.route("**/api/settings**", (route) => {
    const request = route.request();
    if (request.method() === "DELETE") {
      const id = new URL(request.url()).pathname.split("/").pop();
      devices = devices.map((d) => (d.token_id === id ? { ...d, revoked_at: Date.UTC(2026, 2, 4) } : d));
      return route.fulfill({ status: 204 });
    }
    return route.fulfill({ json: { password_managed: false, head: 1240, devices } });
  });
}

const widths = (page: Page) => page.evaluate(() => document.body.scrollWidth);

test("focus goes to the heading after a revoke and back to the button after Escape", async ({ page }) => {
  await serve(page, [dev("t1", "Invented laptop"), dev("t2", "Invented desk")]);
  await page.goto("/settings");
  const opener = page.getByRole("button", { name: "Revoke Invented desk" });
  await opener.click();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toBeHidden();
  await expect(opener).toBeFocused();
  await opener.click();
  await page.getByRole("button", { name: "Revoke device" }).click();
  await expect(page.getByText("Invented desk revoked.")).toBeVisible();
  await expect(page.getByRole("heading", { name: "Devices" })).toBeFocused();
});

test("320px: long device names never scroll sideways", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await serve(page, [dev("t1", LONG), dev("t2", LONG.toUpperCase(), true)]);
  await page.goto("/settings");
  await page.getByText("Revoked devices (1)").click();
  expect(await widths(page)).toBeLessThanOrEqual(320);
  await page.getByRole("button", { name: `Revoke ${LONG}` }).click();
  const dialog = page.getByRole("dialog");
  expect(await dialog.evaluate((d) => d.scrollWidth - d.clientWidth)).toBeLessThanOrEqual(0);
  await dialog.getByRole("button", { name: "Revoke device" }).click();
  await expect(page.getByText("Revoked devices (2)")).toBeVisible();
  expect(await widths(page)).toBeLessThanOrEqual(320);
});

test("1440px: the table button stays on one line", async ({ page }) => {
  await serve(page, [dev("t1", LONG)]);
  await page.goto("/settings");
  const lines = await page.getByRole("button", { name: `Revoke ${LONG}` }).evaluate((button) => {
    const range = document.createRange();
    range.selectNodeContents(button);
    return new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size;
  });
  expect(lines).toBe(1);
});
