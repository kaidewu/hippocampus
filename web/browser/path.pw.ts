import { expect, test as base, type Page } from "@playwright/test";
import { answer, chain, dense, type Dataset } from "./fixture.ts";
import { installProbe, lastMove, nodePositions, now, overlaps, paintedCount, readProbe, screenPosition, settled } from "./probe.ts";

const test = base.extend<{ api: string[] }>({
  api: [
    async ({ page }, run) => {
      const errors: string[] = [];
      const api: string[] = [];
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("request", (r) => {
        const { pathname } = new URL(r.url());
        if (pathname.startsWith("/api/") && pathname !== "/api/session") api.push(`${r.method()} ${pathname}`);
      });
      await page.addInitScript(installProbe);
      await run(api);
      expect(errors).toEqual([]);
    },
    { auto: true },
  ],
});

const ONE_REQUEST = ["GET /api/graph"];
// A throttled shared runner is too slow for the mid-settle timings; 4x runs locally.
const RATES = process.env.CI ? [1] : [1, 4];
const canvas = (page: Page) => page.locator(".graph-canvas canvas");
const map = (page: Page) => page.getByRole("group", { name: /^Graph of/ });
const status = (page: Page) => page.locator(".graph-path-status");
const openButton = (page: Page) => page.getByRole("button", { name: "Find a path between two pages" });
const field = (page: Page, label: "From" | "To") => page.getByLabel(label, { exact: true });
const results = (page: Page, end: "from" | "to") => page.locator(`.graph-path-end[data-end="${end}"] li button`);

async function serve(page: Page, data: Dataset) {
  await page.route("**/api/**", (route) => {
    const body = answer(data, new URL(route.request().url()).pathname);
    return body === undefined ? route.fulfill({ status: 404, json: { error: "not found" } }) : route.fulfill({ json: body });
  });
}

async function openGraph(page: Page, path = "/graph") {
  await page.goto(path);
  await canvas(page).scrollIntoViewIfNeeded();
  await settled(page);
}

const throttle = async (page: Page, rate: number) => {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate });
};

async function choose(page: Page, label: "From" | "To", name: string) {
  await field(page, label).fill(name);
  await results(page, label === "From" ? "from" : "to").filter({ hasText: name }).first().click();
  await page.mouse.move(2, 2);
}

async function path(page: Page, from: string, to: string) {
  if (await openButton(page).isVisible()) await openButton(page).click();
  await choose(page, "From", from);
  await choose(page, "To", to);
}

/** What the canvas draws with these types hidden. */
function typed({ nodes, links }: Dataset, ...hidden: string[]) {
  const kept = nodes.filter((n) => !["Self", ...hidden].includes(n.node_type));
  const keep = new Set(kept.map((n) => n.handle));
  return { nodes: kept, links: links.filter((l) => keep.has(l.source) && keep.has(l.target)) };
}

/** Written apart from the app's search, to check it. */
function distances({ links }: ReturnType<typeof typed>, root: string) {
  const distance = new Map([[root, 0]]);
  for (let step = 1, grew = true; grew; step++) {
    grew = false;
    for (const { source, target } of links) {
      for (const [from, to] of [[source, target], [target, source]] as const) {
        if (distance.get(from) === step - 1 && !distance.has(to)) {
          distance.set(to, step);
          grew = true;
        }
      }
    }
  }
  return distance;
}

/** A page from the middle of the ranking and the page furthest from it. */
function longRoute(graph: ReturnType<typeof typed>, index = 400) {
  const from = graph.nodes[index]!;
  const distance = distances(graph, from.handle);
  const to = graph.nodes.reduce((best, n) => ((distance.get(n.handle) ?? 0) > (distance.get(best.handle) ?? 0) ? n : best), from);
  return { from, to, steps: distance.get(to.handle)! };
}

/** Records the wide link count of every frame from now on. */
const watchWide = (page: Page) =>
  page.evaluate(() => {
    const seen: number[] = [];
    const watch = () => {
      if (seen.at(-1) !== window.__probe.wide) seen.push(window.__probe.wide);
      requestAnimationFrame(watch);
    };
    requestAnimationFrame(watch);
    Object.assign(window, { __wide: seen });
  });
const wideSeen = (page: Page) => page.evaluate(() => (window as unknown as { __wide: number[] }).__wide);

async function expectInside(page: Page, indexes: number[]) {
  await expect
    .poll(async () => {
      const box = (await canvas(page).boundingBox())!;
      const at = await Promise.all(indexes.map((i) => screenPosition(page, i)));
      return at.filter((p) => p.x < box.x || p.x > box.x + box.width || p.y < box.y || p.y > box.y + box.height).length;
    })
    .toBe(0);
}

for (const rate of RATES) {
  test(`chain: the lines light in order, the rest dims and nothing moves, CPU ${rate}x`, async ({ page, api }) => {
    test.setTimeout(120_000);
    await throttle(page, rate);
    await serve(page, chain());
    await openGraph(page);
    await openButton(page).click();
    await choose(page, "From", "Node A");
    await settled(page);
    const before = await nodePositions(page);
    await watchWide(page);
    await choose(page, "To", "Node E");
    await expect(status(page)).toHaveText("A shortest path from Node A to Node E: 4 steps.");
    await expect.poll(async () => (await readProbe(page)).wide).toBe(4);
    await settled(page);
    const seen = await wideSeen(page);
    expect(seen[0]).toBe(0);
    expect(seen).toEqual([...seen].sort((a, b) => a - b));
    // A slow device may paint two steps in one frame, never all of them.
    expect(seen.length).toBeGreaterThan(2);
    expect((await readProbe(page)).dimmed).toBe(6);
    const after = await nodePositions(page);
    expect(Math.max(...after.map(([x, y], i) => Math.hypot(x - before[i]![0], y - before[i]![1])))).toBeLessThan(0.2);
    await expect(page.locator(".graph-path ol > li > p")).toHaveText([/^Node A to Node B/, /^Node B to Node C/, /^Node C to Node D/, /^Node D to Node E/]);
    await expect(page.locator(".graph-path ol > li").nth(1).locator("li > span")).toHaveText(["Node C friend of Node B.", "Node B related to Node C."]);
    await expect(map(page)).toBeFocused();
    expect(api).toEqual(ONE_REQUEST);
  });

  test(`dense: a path chosen mid-settle ends framed unless the reader wheels, CPU ${rate}x`, async ({ page }) => {
    test.setTimeout(240_000);
    await throttle(page, rate);
    const graph = typed(dense());
    const { from, to } = longRoute(graph);
    for (const wheel of [false, true]) {
      await page.goto("/graph");
      await canvas(page).scrollIntoViewIfNeeded();
      await expect.poll(() => paintedCount(page)).toBeGreaterThan(10);
      await path(page, from.name, to.name);
      const picked = await now(page);
      await expect(status(page)).toContainText("A shortest path");
      let zoom = 0;
      if (wheel) {
        await page.waitForTimeout(600);
        await canvas(page).hover({ position: { x: 100, y: 100 } });
        await page.mouse.wheel(0, 300);
        await page.waitForTimeout(300);
        zoom = (await readProbe(page)).zoom;
        await page.mouse.move(2, 2);
      }
      await settled(page);
      // Still laying out at the pick.
      expect((await lastMove(page)) - picked).toBeGreaterThan(500);
      expect(await overlaps(page, 0.5)).toBe(0);
      if (wheel) expect((await readProbe(page)).zoom).toBeCloseTo(zoom, 3);
      else {
        const names = await page.locator(".graph-path ol a").allTextContents();
        await expectInside(page, [from.name, ...names].map((name) => graph.nodes.findIndex((n) => n.name === name)));
        expect((await readProbe(page)).zoom).toBeLessThanOrEqual(3.001);
      }
    }
  });
}

test("dense: the length matches a separate search, with a type hidden and inside Focus", async ({ page, api }) => {
  test.setTimeout(120_000);
  const graph = typed(dense(), "Person");
  const { from, to, steps } = longRoute(graph);
  expect(steps).toBeGreaterThan(2);
  await openGraph(page, "/graph?hide=Person");
  await path(page, from.name, to.name);
  await expect(status(page)).toHaveText(`A shortest path from ${from.name} to ${to.name}: ${steps} steps.`);
  await page.getByRole("button", { name: "Close" }).click();

  await page.getByLabel("Find on this map").fill(from.name);
  await page.locator(".graph-side .graph-find li button").first().click();
  await page.getByRole("button", { name: "Focus on this page" }).click();
  await page.getByRole("radio", { name: "3 steps" }).check();
  const distance = distances(graph, from.handle);
  const near = graph.nodes.find((n) => distance.get(n.handle) === 3)!;
  await path(page, from.name, near.name);
  await expect(status(page)).toHaveText(`A shortest path from ${from.name} to ${near.name}: 3 steps.`);
  await field(page, "To").fill(to.name);
  if (steps > 3) await expect(results(page, "to").filter({ hasText: to.name })).toHaveCount(0);
  expect(api).toEqual(ONE_REQUEST);
});

test("chain: hiding the Place breaks the path and showing it restores it", async ({ page }) => {
  await serve(page, chain());
  await openGraph(page);
  await path(page, "Node A", "Node E");
  await expect.poll(async () => (await readProbe(page)).wide).toBe(4);
  const place = page.getByRole("checkbox", { name: "Place" });
  await place.uncheck();
  await expect(status(page)).toHaveText("No path in this view. Filters, focus or the snapshot limit may hide a connection.");
  await expect.poll(async () => (await readProbe(page)).wide).toBe(0);
  await place.check();
  await expect(status(page)).toContainText("4 steps.");
  await expect.poll(async () => (await readProbe(page)).wide).toBe(4);
});

test("chain: reduced motion lights the whole path at once", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await serve(page, chain());
  await openGraph(page);
  await openButton(page).click();
  await choose(page, "From", "Node A");
  await watchWide(page);
  await choose(page, "To", "Node E");
  await expect.poll(async () => (await readProbe(page)).wide).toBe(4);
  await page.waitForTimeout(1500);
  expect(await wideSeen(page)).toEqual([0, 4]);
});

test("reading the list and changing both ends asks for nothing and adds no history", async ({ page, api }) => {
  test.setTimeout(120_000);
  const graph = typed(dense());
  const { from, to } = longRoute(graph);
  await openGraph(page);
  const history = () => page.evaluate(() => window.history.length);
  const before = await history();
  await path(page, from.name, to.name);
  const items = page.locator(".graph-path ol a, .graph-path ol li li");
  for (const item of await items.all()) await item.hover();
  const links = await page.locator(".graph-path ol a").count();
  await page.locator(".graph-path ol a").first().focus();
  for (let i = 1; i < links; i++) await page.keyboard.press("Tab");
  await path(page, to.name, from.name);
  await expect(status(page)).toContainText(`from ${to.name} to ${from.name}`);
  await page.waitForTimeout(500);
  expect(await history()).toBe(before);
  expect(api).toEqual(ONE_REQUEST);
});

test("keyboard only: open, pick both, read and close", async ({ page, api }) => {
  await serve(page, chain());
  await openGraph(page);
  await openButton(page).focus();
  await page.keyboard.press("Enter");
  await expect(field(page, "From")).toBeFocused();
  const pick = async (name: string) => {
    await page.keyboard.type(name);
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
  };
  await pick("Node A");
  await expect(field(page, "To")).toBeFocused();
  await pick("Node E");
  await expect(map(page)).toBeFocused();
  await expect(page.locator(".graph-stage")).toBeInViewport({ ratio: 0.99 });
  const link = page.locator(".graph-path ol a").first();
  for (let i = 0; i < 30 && !(await link.evaluate((el) => el === document.activeElement)); i++) await page.keyboard.press("Tab");
  await expect(link).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator(".graph-path")).toHaveCount(0);
  await expect(map(page)).toBeFocused();
  expect(api).toEqual(ONE_REQUEST);
});

for (const [width, height] of [[390, 844], [320, 800]] as const) {
  test.describe(`touch at ${width}x${height}`, () => {
    test.use({ viewport: { width, height }, hasTouch: true, isMobile: true });

    test("fits, keeps 44px targets and shows the status", async ({ page, api }, info) => {
      await serve(page, chain());
      await openGraph(page);
      await page.evaluate(() => window.scrollTo(0, 0));
      expect((await page.locator(".graph-stage").boundingBox())!.y + (await page.evaluate(() => window.scrollY))).toBeLessThanOrEqual(480);
      const tall = async (selector: string) => {
        for (const item of await page.locator(selector).all()) expect((await item.boundingBox())!.height).toBeGreaterThanOrEqual(44);
      };
      const noSideScroll = async () =>
        expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBe(0);
      await tall(".graph-path-open");
      await openButton(page).tap();
      await expect(field(page, "From")).toBeFocused();
      await expect(status(page)).toBeInViewport({ ratio: 1 });
      await field(page, "From").fill("Node");
      await tall(".graph-path input, .graph-path li button");
      await noSideScroll();
      await page.screenshot({ path: info.outputPath("path-find.png") });
      await results(page, "from").filter({ hasText: "Node A" }).tap();
      await field(page, "To").fill("Node E");
      await results(page, "to").first().tap();
      await expect(map(page)).toBeFocused();
      await expect.poll(async () => (await readProbe(page)).wide).toBe(4);
      await settled(page);
      await page.screenshot({ path: info.outputPath("path-map.png") });
      await tall(".graph-path button, .graph-path ol a, .graph-path input");
      await noSideScroll();
      await page.screenshot({ path: info.outputPath("path-full.png"), fullPage: true });
      expect(api).toEqual(ONE_REQUEST);
    });
  });
}

test("screenshots of a path in every palette, both modes and forced colors", async ({ page }, info) => {
  test.setTimeout(180_000);
  const { from, to } = longRoute(typed(dense()));
  await openGraph(page);
  await path(page, from.name, to.name);
  await page.waitForTimeout(1600);
  await settled(page);
  await page.screenshot({ path: info.outputPath("path-as-picked.png") });
  await page.screenshot({ path: info.outputPath("path-desktop-full.png"), fullPage: true });
  for (const palette of ["synapse", "grove", "echo", "tide", "graphite"]) {
    for (const scheme of ["light", "dark"]) {
      await page.evaluate(([p, s]) => Object.assign(document.documentElement.dataset, { palette: p, scheme: s }), [palette, scheme]);
      await page.waitForTimeout(400);
      await page.screenshot({ path: info.outputPath(`path-${palette}-${scheme}.png`) });
    }
  }
  await page.emulateMedia({ forcedColors: "active" });
  await page.waitForTimeout(400);
  await expect(status(page)).toBeVisible();
  await page.screenshot({ path: info.outputPath("path-forced.png") });
});
