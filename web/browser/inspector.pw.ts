import { expect, test as base, type Page } from "@playwright/test";
import { answer, chain, dense, type Dataset } from "./fixture.ts";
import { framesDuring, installProbe, lastMove, nodePositions, readProbe, screenPosition, settled } from "./probe.ts";

const test = base.extend<{ api: string[] }>({
  api: [
    async ({ page }, run) => {
      const errors: string[] = [];
      const api: string[] = [];
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("request", (r) => {
        const { pathname } = new URL(r.url());
        if (pathname.startsWith("/api/") && pathname !== "/api/session") api.push(pathname);
      });
      await page.addInitScript(installProbe);
      await run(api);
      expect(errors).toEqual([]);
    },
    { auto: true },
  ],
});

const canvas = (page: Page) => page.locator(".graph-canvas canvas");
const map = (page: Page) => page.getByRole("group", { name: /^Graph of/ });
const dialog = (page: Page) => page.getByRole("dialog", { name: "Source of this relationship" });
const excerpt = (page: Page) => dialog(page).locator("blockquote");
const asked = (api: string[]) => api.filter((p) => p === "/api/relation").length;

async function serve(page: Page, data: Dataset, change: (body: unknown, path: string) => unknown = (body) => body) {
  await page.route("**/api/**", (route) => {
    const url = new URL(route.request().url());
    const body = answer(data, url.pathname, url.searchParams);
    return body === undefined ? route.fulfill({ status: 404, json: { error: "not found" } }) : route.fulfill({ json: change(body, url.pathname) });
  });
}

async function openGraph(page: Page) {
  await page.goto("/graph");
  await canvas(page).scrollIntoViewIfNeeded();
  await settled(page);
}

const indexOf = (data: Dataset, name: string) => data.nodes.findIndex((n) => n.name === name);
const at = (page: Page, data: Dataset, name: string) => screenPosition(page, indexOf(data, name));

async function middle(page: Page, data: Dataset, a: string, b: string) {
  const [p, q] = [await at(page, data, a), await at(page, data, b)];
  return { x: (p.x + q.x) / 2, y: (p.y + q.y) / 2 };
}

/** The hit canvas is repainted at most every 800 ms, so a first press can find nothing. */
async function clickUntilOpen(page: Page, point: { x: number; y: number }) {
  await expect(async () => {
    await page.mouse.move(point.x, point.y);
    await page.waitForTimeout(100);
    await page.mouse.click(point.x, point.y);
    await expect(dialog(page)).toBeVisible({ timeout: 500 });
  }).toPass();
}

const camera = async (page: Page) => {
  const { zoom, offset } = await readProbe(page);
  return { zoom, offset, nodes: await nodePositions(page) };
};

test("chain: a line offers its two relationships, one source is read and nothing on the map moves", async ({ page, api }) => {
  const data = chain();
  await serve(page, data);
  await openGraph(page);
  await page.getByRole("button", { name: "Find a path between two pages" }).click();
  for (const [label, name, end] of [["From", "Node A", "from"], ["To", "Node E", "to"]] as const) {
    await page.getByLabel(label, { exact: true }).fill(name);
    await page.locator(`.graph-path-end[data-end="${end}"] li button`).first().click();
  }
  await expect.poll(async () => (await readProbe(page)).wide).toBe(4);
  await canvas(page).scrollIntoViewIfNeeded();
  await settled(page);
  const before = await camera(page);
  const point = await middle(page, data, "Node B", "Node C");
  await page.mouse.move(point.x, point.y);
  await page.waitForTimeout(1000);
  expect(asked(api)).toBe(0);
  await clickUntilOpen(page, point);
  await expect(dialog(page).getByText("This line holds 2 relationships. Choose one.")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  expect(asked(api)).toBe(0);
  await clickUntilOpen(page, point);
  await dialog(page).getByRole("button", { name: "Node C friend of Node B" }).click();
  await expect(excerpt(page)).toContainText("quorin lantern");
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  await expect(map(page)).toBeFocused();
  await expect(page.locator(".graph-path")).toHaveCount(1);
  expect(await camera(page)).toEqual(before);
  expect(asked(api)).toBe(1);
});

test("a page over its lines still opens, also with a tremor, and a pan from a line opens nothing", async ({ page, api }) => {
  const data = chain();
  await serve(page, data);
  await openGraph(page);
  const line = await middle(page, data, "Node B", "Node C");
  await clickUntilOpen(page, line);
  await page.keyboard.press("Escape");
  await page.mouse.move(line.x, line.y);
  await page.mouse.down();
  await page.mouse.move(line.x + 40, line.y + 20, { steps: 8 });
  await page.mouse.up();
  await page.waitForTimeout(300);
  await expect(dialog(page)).toHaveCount(0);
  await settled(page);
  const node = await at(page, data, "Node B");
  await page.mouse.move(node.x, node.y);
  await page.waitForTimeout(1000);
  await page.mouse.down();
  await page.mouse.move(node.x + 2, node.y);
  await page.mouse.up();
  await expect(page).toHaveURL(new RegExp(`/nodes/${data.nodes[indexOf(data, "Node B")]!.handle.slice(2)}$`));
  await expect(dialog(page)).toHaveCount(0);
  expect(asked(api)).toBe(0);
});

test("keyboard only: find a path, open a source, close it and stay on the button", async ({ page, api }) => {
  await serve(page, chain());
  await openGraph(page);
  await page.getByRole("button", { name: "Find a path between two pages" }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByLabel("From", { exact: true })).toBeFocused();
  for (const name of ["Node A", "Node B"]) {
    await page.keyboard.type(name);
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
  }
  await expect(map(page)).toBeFocused();
  const source = page.getByRole("button", { name: "Source: Node A related to Node B" });
  for (let i = 0; i < 30 && !(await source.evaluate((el) => el === document.activeElement)); i++) await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(dialog(page).getByRole("heading")).toBeFocused();
  await expect(excerpt(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(source).toBeFocused();
  expect(asked(api)).toBe(1);
});

test("article: focus returns to the button, the document opens and Back keeps the scroll", async ({ page, api }) => {
  await page.setViewportSize({ width: 390, height: 500 });
  const data = chain();
  await serve(page, data);
  const b = data.nodes[indexOf(data, "Node B")]!;
  await page.goto(`/nodes/${b.handle.slice(2)}`);
  const source = page.getByRole("button", { name: "Source: Node C friend of Node B" });
  await expect(source).toBeVisible();
  await page.waitForLoadState("networkidle");
  expect(asked(api)).toBe(0);
  await source.click();
  await expect(excerpt(page)).toBeVisible();
  await dialog(page).getByRole("button", { name: "Close" }).click();
  await expect(source).toBeFocused();
  await source.evaluate((el) => el.scrollIntoView({ block: "start" }));
  await source.click();
  const scrolled = await page.evaluate(() => window.scrollY);
  expect(scrolled).toBeGreaterThan(0);
  await dialog(page).getByRole("link", { name: "Open the original document" }).click();
  await expect(page).toHaveURL(/\/docs\/q7m2ka$/);
  await expect(dialog(page)).toHaveCount(0);
  await page.goBack();
  await expect(page.getByRole("heading", { level: 1, name: "Node B" })).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(scrolled);
  await expect(dialog(page)).toHaveCount(0);
});

test("dense at 4x CPU: the map settles, goes idle and a line still answers", async ({ page, api }) => {
  test.setTimeout(240_000);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 4 });
  const data = dense();
  await serve(page, data);
  await openGraph(page);
  const started = await page.evaluate(() => window.__probe.frames.find((f) => f.painted)!.at);
  expect((await lastMove(page)) - started).toBeLessThan(6500);
  await page.waitForTimeout(1500);
  expect(await framesDuring(page, 2000)).toBe(0);
  const box = (await canvas(page).boundingBox())!;
  const since = await page.evaluate(() => performance.now());
  for (let i = 0; i < 20; i++) await page.mouse.move(box.x + 100 + i * 20, box.y + box.height / 2);
  await page.waitForTimeout(1500);
  const work = await page.evaluate((from) => window.__probe.frames.filter((f) => f.at >= from && f.painted).map((f) => f.work).sort((a, b) => a - b), since);
  test.info().annotations.push({ type: "hover frames p50/max ms", description: `${work[Math.floor(work.length / 2)]} / ${work.at(-1)}` });
  expect(asked(api)).toBe(0);
  // A line's middle that is on screen and clear of every page.
  const shown = data.nodes.filter((n) => n.node_type !== "Self");
  const places = await Promise.all(shown.map((_, i) => screenPosition(page, i)));
  const place = new Map(shown.map((n, i) => [n.handle, places[i]!]));
  const point = data.links
    .flatMap((l) => {
      const [a, b] = [place.get(l.source), place.get(l.target)];
      return a && b ? [{ x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }] : [];
    })
    .find((m) => m.x > box.x + 20 && m.x < box.x + box.width - 20 && m.y > box.y + 20 && m.y < Math.min(box.y + box.height, 900) - 20 &&
      places.every((p) => Math.hypot(p.x - m.x, p.y - m.y) > 15));
  expect(point).toBeDefined();
  await clickUntilOpen(page, point!);
});

for (const [width, height] of [[390, 844], [320, 800]] as const) {
  test.describe(`touch at ${width}x${height}`, () => {
    test.use({ viewport: { width, height }, hasTouch: true, isMobile: true });

    test("a tap on a line opens it, a pinch does not, and long text wraps with 44px targets", async ({ page }, info) => {
      const long = "Quorinlanternorchard".repeat(4);
      const data = chain();
      await serve(page, data, (body, path) => {
        if (path !== "/api/relation") return body;
        const found = body as { note: string; from: { name: string }; source: { client: string } };
        return { ...found, note: `${long} and a note that goes on`, from: { ...found.from, name: long }, source: { ...found.source, client: long } };
      });
      await openGraph(page);
      const point = await middle(page, data, "Node B", "Node C");
      const cdp = await page.context().newCDPSession(page);
      const fingers = (spread: number) => [{ x: point.x, y: point.y, id: 1 }, { x: point.x + spread, y: point.y + spread, id: 2 }];
      await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: fingers(30) });
      for (let spread = 34; spread <= 70; spread += 6) await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: fingers(spread) });
      await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
      await page.waitForTimeout(500);
      await expect(dialog(page)).toHaveCount(0);
      await openGraph(page);
      const target = await middle(page, data, "Node B", "Node C");
      await expect(async () => {
        await page.touchscreen.tap(target.x, target.y);
        await expect(dialog(page)).toBeVisible({ timeout: 700 });
      }).toPass();
      const check = async (name: string) => {
        expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBe(0);
        expect(await dialog(page).evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
        for (const item of await dialog(page).locator("button, a").all()) {
          const size = (await item.boundingBox())!;
          expect(Math.min(size.width, size.height)).toBeGreaterThanOrEqual(44);
        }
        // A squeezed "Close" breaks one letter per line.
        expect((await dialog(page).getByRole("button", { name: "Close" }).boundingBox())!.height).toBeLessThan(60);
        await page.screenshot({ path: info.outputPath(`${name}.png`) });
      };
      await check("chooser");
      await dialog(page).getByRole("button", { name: "Node C friend of Node B" }).tap();
      await expect(excerpt(page)).toBeVisible();
      await check("source");
      await dialog(page).evaluate((el) => el.scrollTo(0, el.scrollHeight));
      await check("source-end");
    });
  });
}

test("screenshots of the inspector in every palette, both modes and forced colors", async ({ page }, info) => {
  test.setTimeout(180_000);
  const data = chain();
  await serve(page, data);
  await page.goto(`/nodes/${data.nodes[indexOf(data, "Node B")]!.handle.slice(2)}`);
  await page.screenshot({ path: info.outputPath("article.png"), fullPage: true });
  await page.setViewportSize({ width: 320, height: 800 });
  await page.screenshot({ path: info.outputPath("article-320.png"), fullPage: true });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByRole("button", { name: "Source: Node C friend of Node B" }).click();
  await expect(excerpt(page)).toBeVisible();
  for (const palette of ["synapse", "grove", "echo", "tide", "graphite"]) {
    for (const scheme of ["light", "dark"]) {
      await page.evaluate(([p, s]) => Object.assign(document.documentElement.dataset, { palette: p, scheme: s }), [palette, scheme]);
      await page.waitForTimeout(300);
      await page.screenshot({ path: info.outputPath(`inspector-${palette}-${scheme}.png`) });
    }
  }
  await page.emulateMedia({ forcedColors: "active" });
  await page.waitForTimeout(300);
  await expect(dialog(page)).toBeVisible();
  await page.screenshot({ path: info.outputPath("inspector-forced.png") });
});
