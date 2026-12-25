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
const canvas = (page: Page) => page.locator(".graph-canvas canvas");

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

/** What the canvas draws with these types hidden. */
function typed({ nodes, links }: Dataset, ...hidden: string[]) {
  const kept = nodes.filter((n) => !["Self", ...hidden].includes(n.node_type));
  const keep = new Set(kept.map((n) => n.handle));
  return { nodes: kept, links: links.filter((l) => keep.has(l.source) && keep.has(l.target)) };
}

/** Written apart from the app's search, to check it. */
function within({ nodes, links }: ReturnType<typeof typed>, root: string, steps = Infinity) {
  const distance = new Map([[root, 0]]);
  for (let step = 1, grew = true; grew && step <= steps; step++) {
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
  return {
    nodes: nodes.filter((n) => distance.has(n.handle)),
    links: links.filter((l) => distance.has(l.source) && distance.has(l.target)),
  };
}

type Placed = Map<string, [number, number]>;

/** Positions by handle, once `count` nodes are drawn and still. */
async function placedAt(page: Page, shown: { handle: string }[]): Promise<Placed> {
  await expect.poll(async () => (await readProbe(page)).nodes).toBe(shown.length);
  await settled(page);
  const positions = await nodePositions(page);
  return new Map(shown.map((n, i) => [n.handle, positions[i]!]));
}

const furthest = (now: Placed, before: Placed) =>
  Math.max(0, ...[...now].map(([handle, [x, y]]) => Math.hypot(x - before.get(handle)![0], y - before.get(handle)![1])));

/** Picks the node through the entity list, then presses the selection row button. */
async function focusOn(page: Page, name: string) {
  const list = page.locator(".graph-list");
  if (!(await list.getAttribute("open").then((v) => v !== null))) await list.locator("summary").click();
  await page.locator(`button[aria-label="Show ${name} in graph"]`).click();
  await page.getByRole("button", { name: "Focus on this page" }).click();
  await page.mouse.move(2, 2);
}
const leave = async (page: Page) => {
  await page.getByRole("button", { name: "Leave focus" }).click();
  await page.mouse.move(2, 2);
};
const reach = async (page: Page, label: string) => {
  await page.getByRole("radio", { name: label }).check();
  await page.mouse.move(2, 2);
};

const ROOT = 400;
// A throttled shared runner is too slow for the mid-settle timings; 4x runs locally.
const RATES = process.env.CI ? [1] : [1, 4];

const selectionRow = (page: Page) => page.locator(".graph-selection [role=status]");
const focusButton = (page: Page) => page.getByRole("button", { name: "Focus on this page" });
const field = (page: Page) => page.getByLabel("Find on this map");

/** Picks through the map field, quick enough to land while a layout is running. */
async function find(page: Page, name: string) {
  await field(page).fill(name);
  await page.locator(".graph-find li button", { hasText: name }).first().click();
}

async function offCenter(page: Page, index: number) {
  const at = await screenPosition(page, index);
  const box = (await canvas(page).boundingBox())!;
  return Math.hypot(at.x - box.x - box.width / 2, at.y - box.y - box.height / 2);
}

/** Call right after entering, before anything that scrolls on its own. */
async function expectFocusInView(page: Page) {
  await expect(page.getByRole("group", { name: /^Graph of/ })).toBeFocused();
  await expect(page.locator(".graph-stage")).toBeInViewport({ ratio: 0.99 });
  await expect(page.getByRole("button", { name: "Leave focus" })).toBeInViewport({ ratio: 0.99 });
}

/** All 8 results show without scrolling the popup. */
async function expectWholeList(page: Page) {
  await expect(page.locator(".graph-find li button")).toHaveCount(8);
  await expect(page.locator(".graph-find li button").last()).toBeInViewport({ ratio: 1 });
  const cut = await page.locator(".graph-find-pop").evaluate((el) => el.scrollHeight - el.clientHeight);
  expect(cut).toBeLessThanOrEqual(0);
}

async function expectNoOverlap(page: Page) {
  expect(await overlaps(page, 0.5)).toBe(0);
}

async function expectDrawn(page: Page, expected: ReturnType<typeof typed>) {
  await placedAt(page, expected.nodes);
  expect((await readProbe(page)).links).toBe(expected.links.length);
  await expectNoOverlap(page);
}

async function drag(page: Page, index: number, dx: number) {
  await canvas(page).scrollIntoViewIfNeeded();
  await page.waitForTimeout(900);
  const at = await screenPosition(page, index);
  await page.mouse.move(at.x, at.y);
  await page.waitForTimeout(200);
  await page.mouse.down();
  await page.mouse.move(at.x + dx, at.y, { steps: 8 });
  await page.mouse.up();
}

const median = (values: number[]) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)]!;

for (const rate of RATES) {
  test(`a held Focus draws each reach and leaving restores the map, CPU ${rate}x`, async ({ page, api }) => {
    test.setTimeout(240_000);
    await throttle(page, rate);
    // People are first placed inside Focus.
    await openGraph(page, "/graph?hide=Person");
    const data = dense();
    const whole = typed(data, "Person");
    const root = whole.nodes[ROOT]!;
    const first = await placedAt(page, whole.nodes);
    await find(page, root.name);
    await canvas(page).scrollIntoViewIfNeeded();
    await settled(page);
    const camera = await readProbe(page);

    await focusButton(page).click();
    await page.mouse.move(2, 2);
    const near = within(whole, root.handle, 1);
    await expectDrawn(page, near);
    expect(furthest(await placedAt(page, near.nodes), first)).toBeLessThan(0.2);
    for (const [label, steps] of [["2 steps", 2], ["3 steps", 3], ["Connected group", Infinity]] as const) {
      await reach(page, label);
      const expected = within(whole, root.handle, steps);
      await expectDrawn(page, expected);
      expect(furthest(await placedAt(page, expected.nodes), first)).toBeLessThan(0.2);
      expect((await readProbe(page)).dimmed).toBe(0);
    }

    await reach(page, "3 steps");
    await page.getByRole("checkbox", { name: "Person" }).check();
    await page.mouse.move(2, 2);
    const revealed = within(typed(data), root.handle, 3);
    await expectDrawn(page, revealed);

    const other = revealed.nodes.find((n) => n.handle !== root.handle && n.node_type !== "Person")!;
    await find(page, other.name);
    await focusButton(page).click();
    await page.mouse.move(2, 2);
    await reach(page, "2 steps");
    const rows = page.locator(".graph-focus legend");
    const current = (await rows.textContent())!.slice("Around ".length);
    await expectDrawn(page, within(typed(data), data.nodes.find((n) => n.name === current)!.handle, 2));

    await leave(page);
    expect(furthest(await placedAt(page, whole.nodes), first)).toBeLessThan(0.2);
    await expectNoOverlap(page);
    const after = await readProbe(page);
    expect(after.zoom).toBeCloseTo(camera.zoom, 3);
    expect(Math.hypot(after.offset.x - camera.offset.x, after.offset.y - camera.offset.y)).toBeLessThan(1);

    const before = await nodePositions(page);
    const index = before.findIndex((_, i) => whole.nodes[i]!.degree > 0 && i > 40);
    await find(page, whole.nodes[index]!.name);
    await canvas(page).scrollIntoViewIfNeeded();
    await settled(page);
    await page.getByRole("button", { name: "Clear selection" }).click();
    await drag(page, index, 60);
    await settled(page);
    const moved = (await nodePositions(page)).map(([x, y], i) => Math.hypot(x - before[i]![0], y - before[i]![1]));
    expect(moved[index]!).toBeGreaterThan(1);
    // Measured 3 to 12 when the hold is right and 35 with a zero-tick hold, which leaves alpha at 1.
    expect(median(moved.filter((_, i) => i !== index))).toBeLessThan(20);
    expect(api).toEqual(ONE_REQUEST);
  });

  test(`a type hidden after the layout comes back inside Focus without overlap, CPU ${rate}x`, async ({ page }) => {
    test.setTimeout(180_000);
    await throttle(page, rate);
    await openGraph(page);
    const data = dense();
    const without = typed(data, "Person");
    const root = without.nodes[ROOT]!;
    await page.getByRole("checkbox", { name: "Person" }).uncheck();
    const first = await placedAt(page, without.nodes);
    await find(page, root.name);
    await focusButton(page).click();
    await reach(page, "3 steps");
    await placedAt(page, within(without, root.handle, 3).nodes);
    await page.getByRole("checkbox", { name: "Person" }).check();
    await page.mouse.move(2, 2);
    const revealed = within(typed(data), root.handle, 3);
    await expectDrawn(page, revealed);
    const inside = await placedAt(page, revealed.nodes);
    expect(furthest(new Map([...inside].filter(([handle]) => first.has(handle))), first)).toBeLessThan(0.2);
    await leave(page);
    expect(furthest(await placedAt(page, without.nodes), first)).toBeLessThan(0.2);
    await expectNoOverlap(page);
  });

  test(`Focus entered mid-settle lays out and leaving finishes the map, CPU ${rate}x`, async ({ page, api }) => {
    test.setTimeout(180_000);
    await throttle(page, rate);
    const whole = typed(dense());
    const root = whole.nodes[ROOT]!;
    await page.goto("/graph");
    await canvas(page).scrollIntoViewIfNeeded();
    await expect.poll(() => paintedCount(page)).toBeGreaterThan(10);
    await find(page, root.name);
    // The pick took the camera, so leaving puts this zoom back and does not refit.
    const { zoom } = await readProbe(page);
    await focusButton(page).click();
    const entered = await now(page);
    await page.mouse.move(2, 2);
    const near = within(whole, root.handle, 1);
    await expectDrawn(page, near);
    // A layout of its own ran, so the entry was not held.
    expect((await lastMove(page)) - entered).toBeGreaterThan(500);
    await leave(page);
    await placedAt(page, whole.nodes);
    await expectNoOverlap(page);
    expect((await readProbe(page)).zoom).toBeCloseTo(zoom, 3);
    expect(api).toEqual(ONE_REQUEST);
  });

  test(`a pick mid-settle ends centered unless the reader wheels, CPU ${rate}x`, async ({ page, api }) => {
    test.setTimeout(180_000);
    await throttle(page, rate);
    const { nodes } = typed(dense());
    for (const wheel of [false, true]) {
      await page.goto("/graph");
      await canvas(page).scrollIntoViewIfNeeded();
      await expect.poll(() => paintedCount(page)).toBeGreaterThan(10);
      await find(page, nodes[ROOT]!.name);
      if (wheel) {
        await canvas(page).hover({ position: { x: 100, y: 100 } });
        await page.mouse.wheel(0, -200);
      }
      await page.mouse.move(2, 2);
      await placedAt(page, nodes);
      if (wheel) expect(await offCenter(page, ROOT)).toBeGreaterThan(2);
      else await expect.poll(() => offCenter(page, ROOT)).toBeLessThan(2);
    }
    expect(api).toEqual(["GET /api/graph", "GET /api/graph"]);
  });
}

test("at 3 steps nothing is dimmed and names appear as the reader zooms in", async ({ page }) => {
  await openGraph(page);
  await focusOn(page, typed(dense()).nodes[ROOT]!.name);
  await reach(page, "3 steps");
  await settled(page);
  const out = page.getByRole("button", { name: "Zoom out" });
  for (let i = 0; i < 5; i++) await out.click();
  await settled(page);
  const far = (await readProbe(page)).labels;
  for (let i = 0; i < 5; i++) await page.getByRole("button", { name: "Zoom in" }).click();
  await settled(page);
  const close = await readProbe(page);
  expect(close.labels).toBeGreaterThan(far);
  expect(close.dimmed).toBe(0);
});

test("reduced motion: entering and leaving Focus paint no animation", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openGraph(page);
  const { nodes } = typed(dense());
  await find(page, nodes[ROOT]!.name);
  await settled(page);
  const states = (act: () => Promise<unknown>) =>
    (async () => {
      await page.evaluate(() => {
        const seen = new Set<string>();
        const watch = () => {
          const { zoom, offset, nodes } = window.__probe;
          seen.add(JSON.stringify([zoom, offset, nodes.length, nodes[0]]));
          requestAnimationFrame(watch);
        };
        requestAnimationFrame(watch);
        Object.assign(window, { __seen: seen });
      });
      await act();
      await page.waitForTimeout(1500);
      return page.evaluate(() => (window as unknown as { __seen: Set<string> }).__seen.size);
    })();
  // The state before, at most one with the new nodes under the old camera, and the framed one.
  expect(await states(() => focusButton(page).click())).toBeLessThanOrEqual(3);
  await expectNoOverlap(page);
  expect(await states(() => page.getByRole("button", { name: "Leave focus" }).click())).toBeLessThanOrEqual(3);
  await expectNoOverlap(page);
});

test("chain: every scope draws the expected pages, with and without Places", async ({ page, api }) => {
  await serve(page, chain());
  await openGraph(page);
  const count = (n: number) => expect.poll(async () => (await readProbe(page)).nodes).toBe(n);
  await find(page, "Node A");
  await focusButton(page).click();
  for (const [label, n] of [["1 step", 4], ["2 steps", 6], ["3 steps", 7], ["Connected group", 8]] as const) {
    await reach(page, label);
    await count(n);
    await settled(page);
    await expectNoOverlap(page);
    await expect(page.locator(".graph-status")).toContainText(`${n} entities`);
    await expect(page.locator(".graph-list summary")).toHaveText(`List the ${n} entities in view`);
  }
  await page.getByRole("checkbox", { name: "Place" }).uncheck();
  for (const label of ["Connected group", "1 step", "2 steps", "3 steps"]) {
    await reach(page, label);
    await count(3);
    await expect(page.locator(".graph-status")).toContainText("3 entities and 3 links shown.");
  }
  await leave(page);
  await count(11);
  await page.getByRole("checkbox", { name: "Place" }).uncheck();
  await page.getByRole("checkbox", { name: "Hide entities with no links in view" }).check();
  await count(8);
  await expect(page.locator(".graph-status")).toContainText("2 with no links in this view are hidden.");
  await expect(page).toHaveURL(/unlinked=hide/);
  await page.reload();
  await canvas(page).scrollIntoViewIfNeeded();
  await count(8);
  expect(api).toEqual(["GET /api/graph", "GET /api/graph"]);
});

test("keyboard only: find, pick, focus, change the reach and leave", async ({ page, api }) => {
  await openGraph(page);
  const tabTo = async (locator: ReturnType<Page["locator"]>) => {
    for (let i = 0; i < 40; i++) {
      if (await locator.evaluate((el) => el === document.activeElement)) return;
      await page.keyboard.press("Tab");
    }
    throw new Error("never focused");
  };
  const map = page.getByRole("group", { name: /^Graph of/ });
  await field(page).focus();
  await page.keyboard.type(typed(dense()).nodes[ROOT]!.name);
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(map).toBeFocused();
  await tabTo(focusButton(page));
  await page.keyboard.press("Enter");
  await expect(map).toBeFocused();
  await tabTo(page.getByRole("radio", { name: "1 step" }));
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("radio", { name: "2 steps" })).toBeChecked();
  await expect(page.getByRole("radio", { name: "2 steps" })).toBeFocused();
  await tabTo(page.getByRole("button", { name: "Leave focus" }));
  await page.keyboard.press("Enter");
  await expect(map).toBeFocused();
  await expect(page.locator(".graph-focus")).toHaveCount(0);
  expect(api).toEqual(ONE_REQUEST);
});

for (const [width, height] of [[390, 844], [320, 800]] as const) {
  test.describe(`touch at ${width}x${height}`, () => {
    test.use({ viewport: { width, height }, hasTouch: true, isMobile: true });

    test("fits, keeps 44px targets and keeps the map in view in Focus", async ({ page, api }, info) => {
      await openGraph(page);
      await page.evaluate(() => window.scrollTo(0, 0));
      expect((await page.locator(".graph-stage").boundingBox())!.y + (await page.evaluate(() => window.scrollY))).toBeLessThanOrEqual(480);
      const tall = async (locator: ReturnType<Page["locator"]>) => {
        for (const item of await locator.all()) expect((await item.boundingBox())!.height).toBeGreaterThanOrEqual(44);
      };
      const noSideScroll = async () =>
        expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBe(0);
      await tall(field(page));
      await field(page).fill("a");
      await tall(page.locator(".graph-find li button"));
      await noSideScroll();
      await page.screenshot({ path: info.outputPath("find.png") });
      await expectWholeList(page);
      await page.locator(".graph-find li button").first().tap();
      await expect(selectionRow(page)).toBeInViewport();
      await expect(focusButton(page)).toBeInViewport();
      await focusButton(page).tap();
      await expectFocusInView(page);
      await page.screenshot({ path: info.outputPath("focus-entered.png") });
      await tall(page.locator(".graph-focus label, .graph-focus button, .graph-selection button, .graph-selection a"));
      await noSideScroll();
      await settled(page);
      await expectNoOverlap(page);
      await page.screenshot({ path: info.outputPath("focus.png"), fullPage: true });
      await page.screenshot({ path: info.outputPath("focus-screen.png") });
      await field(page).fill("a");
      await page.locator(".graph-find li button").first().tap();
      await expect(selectionRow(page)).toBeInViewport({ ratio: 1 });
      expect(api).toEqual(ONE_REQUEST);
    });
  });
}

test.describe("short touch screen at 320x568", () => {
  test.use({ viewport: { width: 320, height: 568 }, hasTouch: true, isMobile: true });

  test("entering Focus keeps the whole map on screen", async ({ page }, info) => {
    await openGraph(page);
    await field(page).fill("a");
    await page.locator(".graph-find li button").first().tap();
    await focusButton(page).tap();
    await expect(page.getByRole("group", { name: /^Graph of/ })).toBeFocused();
    await expect(page.locator(".graph-stage")).toBeInViewport({ ratio: 0.99 });
    await expect(page.getByRole("radio", { name: "1 step" })).toBeInViewport({ ratio: 0.99 });
    await page.screenshot({ path: info.outputPath("focus-entered.png") });
  });
});

test.describe("desktop at 1280x800", () => {
  test.use({ viewport: { width: 1280, height: 800 } });

  test("entering Focus keeps the map, its controls and the status on screen", async ({ page }, info) => {
    await openGraph(page);
    await page.evaluate(() => window.scrollTo(0, 0));
    await field(page).fill("a");
    await expectWholeList(page);
    await page.screenshot({ path: info.outputPath("find.png") });
    await page.locator(".graph-find li button").first().click();
    await focusButton(page).click();
    await expectFocusInView(page);
    await expect(page.locator(".graph-status")).toBeInViewport({ ratio: 1 });
    await settled(page);
    await page.screenshot({ path: info.outputPath("focus-entered.png") });
  });
});

test("screenshots of Focus in every palette, both modes and forced colors", async ({ page }, info) => {
  test.setTimeout(120_000);
  await openGraph(page);
  await focusOn(page, typed(dense()).nodes[ROOT]!.name);
  await settled(page);
  await page.screenshot({ path: info.outputPath("focus-as-entered.png") });
  await reach(page, "2 steps");
  await page.evaluate(() => window.scrollTo(0, 0));
  await settled(page);
  await expectNoOverlap(page);
  for (const palette of ["synapse", "grove", "echo", "tide", "graphite"]) {
    for (const scheme of ["light", "dark"]) {
      await page.evaluate(([p, s]) => Object.assign(document.documentElement.dataset, { palette: p, scheme: s }), [palette, scheme]);
      await page.waitForTimeout(400);
      await page.screenshot({ path: info.outputPath(`focus-${palette}-${scheme}.png`), fullPage: true });
    }
  }
  await page.emulateMedia({ forcedColors: "active" });
  await page.waitForTimeout(400);
  await expect(page.getByRole("button", { name: "Leave focus" })).toBeVisible();
  await page.screenshot({ path: info.outputPath("focus-forced.png") });
  await field(page).fill("a");
  await page.screenshot({ path: info.outputPath("find-desktop.png") });
});
