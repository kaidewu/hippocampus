import { expect, test as base, type Page } from "@playwright/test";
import { answer, dense, empty, hub, isolated, onlySelf, small, type Dataset } from "./fixture.ts";
import { framesDuring, installProbe, lastMove, nodePositions, now, overlaps, paintedCount, readProbe, screenPosition, settled } from "./probe.ts";

/** API requests other than the session check. Every test also fails on any page error. */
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
const ALL_TYPES = "Person,Place,Event,Theme,Emotion,Goal,OpenThread,Value,Term,Routine,Health,Item,Brand";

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

/** What the canvas draws while Self is hidden. */
function withoutSelf({ nodes, links }: Dataset) {
  const self = nodes.find((n) => n.node_type === "Self")?.handle;
  return {
    nodes: nodes.filter((n) => n.handle !== self).length,
    links: links.filter((l) => l.source !== self && l.target !== self).length,
  };
}

/** The hit canvas repaints at most every 800ms, so rest on the node before pressing. */
async function hover(page: Page, index: number) {
  await page.waitForTimeout(900);
  const at = await screenPosition(page, index);
  await page.mouse.move(at.x, at.y);
  await page.waitForTimeout(200);
  return at;
}

async function setTabHidden(page: Page, hidden: boolean) {
  await page.evaluate((value) => {
    Object.defineProperty(document, "hidden", { configurable: true, value });
    Object.defineProperty(document, "visibilityState", { configurable: true, value: value ? "hidden" : "visible" });
    document.dispatchEvent(new Event("visibilitychange"));
  }, hidden);
}

test("1,000 nodes: one request, links drawn, settles within 4.5s and goes idle", async ({ page, api }) => {
  await openGraph(page);
  const drawn = await readProbe(page);
  expect({ nodes: drawn.nodes, links: drawn.links }).toEqual(withoutSelf(dense()));
  expect(drawn.nonFinite).toBe(0);
  const started = await page.evaluate(() => window.__probe.frames.find((f) => f.painted)!.at);
  expect((await lastMove(page)) - started).toBeLessThan(4600);
  await page.waitForTimeout(1500);
  expect(await framesDuring(page, 2000)).toBe(0);
  expect(api).toEqual(ONE_REQUEST);
});

test("no two circles overlap, at fit or zoomed in", async ({ page }) => {
  await openGraph(page);
  const fit = (await readProbe(page)).zoom;
  // The dense fixture had about 390 pairs past this tolerance before the collision force.
  expect(await overlaps(page, 0.5)).toBe(0);
  const box = (await canvas(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  for (let i = 0; i < 4; i++) await page.mouse.wheel(0, -400);
  await expect.poll(async () => (await readProbe(page)).zoom).toBeGreaterThan(fit * 2);
  await settled(page);
  expect(await overlaps(page, 0.5)).toBe(0);
});

/** Overlapping pairs once `count` nodes are drawn and still. */
async function overlapsAt(page: Page, count: number) {
  await expect.poll(async () => (await readProbe(page)).nodes).toBe(count);
  await settled(page);
  return overlaps(page, 0.5);
}

const shownCount = (...hidden: string[]) => dense().nodes.filter((n) => !hidden.includes(n.node_type)).length;

test("a hub with 300 neighbors has no overlap", async ({ page }) => {
  await serve(page, hub());
  await openGraph(page);
  expect(await overlaps(page, 0.5)).toBe(0);
});

for (const reducedMotion of ["no-preference", "reduce"] as const) {
  test(`no overlap while filtering and unfiltering, motion ${reducedMotion}`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion });
    await openGraph(page);
    const person = page.getByRole("checkbox", { name: "Person" });
    await person.uncheck();
    expect(await overlapsAt(page, shownCount("Self", "Person"))).toBe(0);
    await page.getByRole("checkbox", { name: "Show Self" }).check();
    expect(await overlapsAt(page, shownCount("Person"))).toBe(0);
    await person.check();
    expect(await overlapsAt(page, shownCount())).toBe(0);
  });
}

test("reduced motion: a type hidden from the start appears without overlap", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openGraph(page, "/graph?hide=Person");
  await page.getByRole("checkbox", { name: "Person" }).check();
  expect(await overlapsAt(page, shownCount("Self"))).toBe(0);
});

test("reduced motion: a layout made while a type was hidden does not land on it", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const hidden = ALL_TYPES.split(",").filter((t) => t !== "Person");
  await openGraph(page, `/graph?hide=${hidden}`);
  const person = page.getByRole("checkbox", { name: "Person", exact: true });
  await person.uncheck();
  await page.getByRole("checkbox", { name: "Place", exact: true }).check();
  await settled(page);
  await person.check();
  expect(await overlapsAt(page, dense().nodes.filter((n) => n.node_type === "Person" || n.node_type === "Place").length)).toBe(0);
});

test("empty snapshot shows the empty state", async ({ page }) => {
  await serve(page, empty());
  await page.goto("/graph");
  await expect(page.getByText("No entities yet.")).toBeVisible();
  await expect(canvas(page)).toHaveCount(0);
});

test("all types filtered out shows the filtered state", async ({ page }) => {
  await page.goto(`/graph?hide=${ALL_TYPES}`);
  await expect(page.getByText("No entities match these filters.")).toBeVisible();
  await expect(canvas(page)).toHaveCount(0);
});

test("only Self offers to show it", async ({ page }) => {
  await serve(page, onlySelf());
  await page.goto("/graph");
  await expect(page.getByText("Only Self is here so far.")).toBeVisible();
  await page.getByRole("button", { name: "Show Self" }).click();
  await settled(page);
  expect((await readProbe(page)).nodes).toBe(1);
});

test("a failed snapshot can be retried", async ({ page, api }) => {
  let failures = 2; // the query client retries a 500 once on its own
  await page.route("**/api/graph", (route) => (failures-- > 0 ? route.fulfill({ status: 500, json: { error: "boom" } }) : route.continue()));
  await page.goto("/graph");
  await expect(page.getByRole("alert")).toContainText("Could not load graph.");
  expect(api).toHaveLength(2);
  await page.getByRole("button", { name: "Retry" }).click();
  await settled(page);
  expect(api).toHaveLength(3);
});

for (const [title, data] of [
  ["isolated nodes only", isolated()],
  ["one hub with 300 neighbors", hub()],
] as const) {
  test(`${title}: draws everything at finite positions`, async ({ page }) => {
    await serve(page, data);
    await openGraph(page);
    const drawn = await readProbe(page);
    expect({ nodes: drawn.nodes, links: drawn.links, nonFinite: drawn.nonFinite }).toEqual({
      nodes: data.nodes.length,
      links: data.links.length,
      nonFinite: 0,
    });
  });
}

test("a click opens the article and Back does not refetch the graph", async ({ page, api }) => {
  const data = small();
  const key = data.nodes[0]!.handle.slice(2);
  await serve(page, data);
  await openGraph(page);
  await hover(page, 0);
  await page.mouse.down();
  await page.mouse.up();
  await expect(page).toHaveURL(new RegExp(`/nodes/${key}$`));
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(data.nodes[0]!.name);
  await page.goBack();
  await settled(page);
  expect(api.filter((r) => r === "GET /api/graph")).toHaveLength(1);
  expect(api.filter((r) => r === `GET /api/nodes/${key}`)).toHaveLength(1);
});

test("a 40px drag does not open the article", async ({ page, api }) => {
  await serve(page, small());
  await openGraph(page);
  const at = await hover(page, 0);
  await page.mouse.down();
  await page.mouse.move(at.x + 40, at.y, { steps: 8 });
  await page.mouse.up();
  await page.waitForTimeout(500);
  await expect(page).toHaveURL(/\/graph$/);
  expect(api).toEqual(ONE_REQUEST);
});

test("labels are painted, and hovering dims the rest until the pointer leaves", async ({ page, api }) => {
  await openGraph(page);
  const dimmed = async () => (await readProbe(page)).dimmed;
  const before = await nodePositions(page);
  const { labels } = await readProbe(page);
  expect(labels).toBeGreaterThan(0);
  expect(labels).toBeLessThanOrEqual(40);
  expect(await dimmed()).toBe(0);
  await hover(page, 0);
  await expect.poll(dimmed).toBeGreaterThan(0);
  await page.mouse.move(2, 2);
  await expect.poll(dimmed).toBe(0);
  expect(await nodePositions(page)).toEqual(before);
  expect(api).toEqual(ONE_REQUEST);
});

test("node fills follow the palette, color-mix included", async ({ page }) => {
  await serve(page, small());
  await openGraph(page);
  await page.evaluate(() => {
    const fills = new Set<string>();
    const native = CanvasRenderingContext2D.prototype.fill as (this: CanvasRenderingContext2D) => void;
    CanvasRenderingContext2D.prototype.fill = function (this: CanvasRenderingContext2D) {
      if (this.canvas.isConnected) fills.add(String(this.fillStyle));
      native.call(this);
    };
    Object.assign(window, { __fills: fills });
  });
  for (const palette of ["grove", "tide"]) {
    const expected = await page.evaluate((name) => {
      (window as unknown as { __fills: Set<string> }).__fills.clear();
      document.documentElement.dataset.palette = name;
      const ctx = document.createElement("canvas").getContext("2d")!;
      return [1, 2, 3, 4, 5, 6].map((i) => {
        ctx.fillStyle = "#010203";
        ctx.fillStyle = getComputedStyle(document.documentElement).getPropertyValue(`--node-${i}`).trim();
        return String(ctx.fillStyle);
      });
    }, palette);
    expect(expected).not.toContain("#010203");
    expect(new Set(expected).size).toBe(6);
    await expect.poll(() => page.evaluate(() => [...(window as unknown as { __fills: Set<string> }).__fills])).toEqual(expect.arrayContaining(expected));
  }
});

test("camera, filters and theme add no requests", async ({ page, api }) => {
  await openGraph(page);
  const box = (await canvas(page).boundingBox())!;
  await page.mouse.move(box.x + 20, box.y + 20);
  const { zoom, offset } = await readProbe(page);
  await page.mouse.wheel(0, -300);
  await expect.poll(async () => (await readProbe(page)).zoom).not.toBe(zoom);
  const zoomed = (await readProbe(page)).offset;
  expect(zoomed).not.toEqual(offset);
  await page.mouse.down();
  await page.mouse.move(box.x + 120, box.y + 80, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await readProbe(page)).offset).not.toEqual(zoomed);
  await page.getByRole("group", { name: /^Graph of/ }).focus();
  for (const key of ["ArrowLeft", "ArrowDown", "+", "-", "0"]) await page.keyboard.press(key);
  for (const name of ["Zoom in", "Zoom out", "Fit to view"]) await page.getByRole("button", { name }).click();
  await page.getByRole("checkbox", { name: "Person" }).uncheck();
  await page.getByRole("checkbox", { name: "Show Self" }).check();
  await page.evaluate(() => document.documentElement.setAttribute("data-scheme", "dark"));
  await settled(page);
  const drawn = await readProbe(page);
  const shown = dense().nodes.filter((n) => n.node_type !== "Person").length;
  expect({ nodes: drawn.nodes, nonFinite: drawn.nonFinite }).toEqual({ nodes: shown, nonFinite: 0 });
  expect(api).toEqual(ONE_REQUEST);
});

test("hiding a settled graph, by scroll or tab, restarts no layout", async ({ page, api }) => {
  await openGraph(page);
  await page.locator(".graph-list summary").click();
  await expect(page.locator(".graph-list table")).toBeVisible();
  const mark = await now(page);
  await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
  await expect(canvas(page)).not.toBeInViewport();
  await page.waitForTimeout(500);
  await canvas(page).scrollIntoViewIfNeeded();
  await setTabHidden(page, true);
  await page.waitForTimeout(500);
  await setTabHidden(page, false);
  await page.waitForTimeout(1500);
  expect(await lastMove(page)).toBeLessThan(mark);
  expect(api).toEqual(ONE_REQUEST);
});

/** Opens the dense graph and returns while its layout is still unfolding. */
async function openMidSettle(page: Page) {
  await page.goto("/graph");
  await canvas(page).scrollIntoViewIfNeeded();
  await expect.poll(() => paintedCount(page)).toBeGreaterThan(20);
}

async function expectResumed(page: Page, returned: number) {
  await page.waitForTimeout(6000);
  const moved = await lastMove(page);
  expect(moved - returned).toBeGreaterThan(1000);
  expect(moved - returned).toBeLessThan(4600);
  expect(await overlaps(page, 0.5)).toBe(0);
}

test("a layout hidden mid-settle by scrolling resumes and finishes", async ({ page, api }) => {
  await page.goto("/graph");
  await page.locator(".graph-list summary").click();
  await canvas(page).scrollIntoViewIfNeeded();
  await expect.poll(() => paintedCount(page)).toBeGreaterThan(20);
  await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
  await expect(canvas(page)).not.toBeInViewport();
  await page.waitForTimeout(5000);
  const returned = await now(page);
  await canvas(page).scrollIntoViewIfNeeded();
  await expectResumed(page, returned);
  expect(api).toEqual(ONE_REQUEST);
});

test("a layout hidden mid-settle by a tab switch resumes and finishes", async ({ page, api }) => {
  await openMidSettle(page);
  await setTabHidden(page, true);
  await page.waitForTimeout(5000);
  const returned = await now(page);
  expect(await lastMove(page)).toBeLessThan(returned - 4000);
  await setTabHidden(page, false);
  await expectResumed(page, returned);
  expect(api).toEqual(ONE_REQUEST);
});

test("a wheel during the layout takes the camera from the automatic fit", async ({ page }) => {
  await openMidSettle(page);
  const box = (await canvas(page).boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(0, -400);
  await page.waitForTimeout(300);
  const { zoom, offset } = await readProbe(page);
  await page.waitForTimeout(6000);
  const after = await readProbe(page);
  expect({ zoom: after.zoom, offset: after.offset }).toEqual({ zoom, offset });
});

test("reduced motion: neither a filter nor Show Self moves a node already shown", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openGraph(page);
  const all = dense().nodes;
  const withoutSelfNodes = all.filter((n) => n.node_type !== "Self");
  const at = async (shown: typeof all) => {
    await expect.poll(async () => (await readProbe(page)).nodes).toBe(shown.length);
    const positions = await nodePositions(page);
    return new Map(shown.map((n, i) => [n.handle, positions[i]!]));
  };
  const first = await at(withoutSelfNodes);
  await page.getByRole("checkbox", { name: "Person" }).uncheck();
  const filtered = await at(withoutSelfNodes.filter((n) => n.node_type !== "Person"));
  // A tolerance, because node centers carry rounding noise across zoom levels.
  const unmoved = (now: typeof first, before: typeof first) => {
    for (const [handle, [x, y]] of before) {
      expect(now.get(handle)![0]).toBeCloseTo(x, 1);
      expect(now.get(handle)![1]).toBeCloseTo(y, 1);
    }
  };
  unmoved(first, filtered);
  await page.getByRole("checkbox", { name: "Show Self" }).check();
  const withSelf = await at(all.filter((n) => n.node_type !== "Person"));
  unmoved(withSelf, filtered);
});

test("reduced motion paints a settled layout first", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await openGraph(page);
  expect(await page.evaluate(() => window.__probe.frames.filter((f) => f.moved).length)).toBe(1);
});

test("an article with 12 neighbors draws its local map", async ({ page }) => {
  const data = small();
  await serve(page, data);
  await openGraph(page, `/nodes/${data.nodes[0]!.handle.slice(2)}`);
  const drawn = await readProbe(page);
  expect({ nodes: drawn.nodes, links: drawn.links, nonFinite: drawn.nonFinite }).toEqual({ nodes: 13, links: 12, nonFinite: 0 });
});

test.describe("touch at 390x844", () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

  test("no two circles overlap at fit", async ({ page }) => {
    await openGraph(page);
    expect(await overlaps(page, 0.5)).toBe(0);
  });

  test("a tap opens the article", async ({ page }) => {
    const data = small();
    await serve(page, data);
    await openGraph(page);
    await page.waitForTimeout(900);
    const at = await screenPosition(page, 0);
    await page.touchscreen.tap(at.x, at.y);
    await expect(page).toHaveURL(new RegExp(`/nodes/${data.nodes[0]!.handle.slice(2)}$`));
  });

  test("a pinch on empty canvas zooms the map", async ({ page, api }) => {
    await openGraph(page);
    const before = (await readProbe(page)).zoom;
    const box = (await canvas(page).boundingBox())!;
    const cdp = await page.context().newCDPSession(page);
    // Below the fitted graph, clear of every node.
    const fingers = (spread: number) =>
      [-spread, spread].map((dx, id) => ({ x: box.x + box.width / 2 + dx, y: box.y + box.height * 0.88, id }));
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: fingers(30) });
    for (let spread = 40; spread <= 120; spread += 10) {
      await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: fingers(spread) });
    }
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await expect.poll(async () => (await readProbe(page)).zoom).toBeGreaterThan(before * 1.5);
    expect(api).toEqual(ONE_REQUEST);
  });

  test("a pinch that starts on nodes zooms the map", async ({ page, api }) => {
    await openGraph(page);
    expect(await page.evaluate(() => window.matchMedia("(pointer: coarse)").matches)).toBe(true);
    await page.waitForTimeout(900);
    const { zoom } = await readProbe(page);
    const first = await screenPosition(page, 0);
    let second = first;
    for (let i = 1; i < 200; i++) {
      second = await screenPosition(page, i);
      const gap = Math.hypot(second.x - first.x, second.y - first.y);
      if (gap > 30 && gap < 90) break;
    }
    const cdp = await page.context().newCDPSession(page);
    const fingers = (spread: number) => {
      const mid = { x: (first.x + second.x) / 2, y: (first.y + second.y) / 2 };
      return [first, second].map((p, id) => ({ x: mid.x + (p.x - mid.x) * spread, y: mid.y + (p.y - mid.y) * spread, id }));
    };
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: fingers(1) });
    for (let spread = 1.25; spread <= 3; spread += 0.25) {
      await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: fingers(spread) });
    }
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await expect.poll(async () => (await readProbe(page)).zoom).toBeGreaterThan(zoom * 1.5);
    await expect(page).toHaveURL(/\/graph$/);
    expect(api).toEqual(ONE_REQUEST);
  });

  test("the filters start closed and the map starts within 480px", async ({ page }) => {
    await page.goto("/graph");
    expect((await page.locator(".graph-stage").boundingBox())!.y).toBeLessThanOrEqual(480);
    await expect(page.getByRole("checkbox", { name: "Person" })).toBeHidden();
    await page.locator(".graph-filters summary").click();
    await expect(page.getByRole("checkbox", { name: "Person" })).toBeVisible();
  });

  test("no horizontal page scroll at 320px", async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 800 });
    await openGraph(page);
    expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBe(0);
  });
});

test("returning to the tab or the network after 31s asks for nothing", async ({ page, api }) => {
  await openGraph(page);
  await page.evaluate(() => {
    const real = Date.now;
    Date.now = () => real() + 31_000;
    // The query client listens on window: a focus event alone, or one on document that does not bubble, proves nothing.
    for (const name of ["visibilitychange", "focus", "offline", "online"]) window.dispatchEvent(new Event(name));
  });
  await page.waitForTimeout(1000);
  expect(api).toEqual(ONE_REQUEST);
});

test("Show in graph centers and emphasizes without zooming, and Clear undoes it", async ({ page, api }) => {
  await openGraph(page);
  const shown = dense().nodes.filter((n) => n.node_type !== "Self");
  const index = 400;
  const { name } = shown[index]!;
  const map = page.getByRole("group", { name: /^Graph of/ });
  const show = page.locator(`button[aria-label="Show ${name} in graph"]`);
  const offCenter = async () => {
    const at = await screenPosition(page, index);
    const box = (await canvas(page).boundingBox())!;
    return Math.hypot(at.x - box.x - box.width / 2, at.y - box.y - box.height / 2);
  };
  await page.locator(".graph-list summary").click();
  const { zoom } = await readProbe(page);
  expect(await offCenter()).toBeGreaterThan(20);

  await show.click();
  await page.mouse.move(2, 2);
  await expect(map).toBeFocused();
  await expect.poll(offCenter).toBeLessThan(2);
  await expect(page.locator(".graph-selection [role=status]")).toContainText(`Selected: ${name}, `);
  await expect(show).toHaveAttribute("aria-pressed", "true");
  await expect.poll(async () => (await readProbe(page)).dimmed).toBeGreaterThan(0);

  await page.keyboard.press("ArrowLeft");
  await expect.poll(offCenter).toBeGreaterThan(20);
  await show.click();
  await page.mouse.move(2, 2);
  await expect.poll(offCenter).toBeLessThan(2);
  expect((await readProbe(page)).zoom).toBeCloseTo(zoom, 5);

  await page.getByRole("button", { name: "Clear selection" }).click();
  await page.mouse.move(2, 2);
  await expect(map).toBeFocused();
  await expect.poll(async () => (await readProbe(page)).dimmed).toBe(0);
  expect(api).toEqual(ONE_REQUEST);
});

test("the map starts on the first desktop screen, beside the filters", async ({ page }) => {
  await page.goto("/graph");
  const stage = (await page.locator(".graph-stage").boundingBox())!;
  const filters = (await page.locator(".graph-filters").boundingBox())!;
  expect(stage.y).toBeLessThan(900);
  expect(filters.x + filters.width).toBeLessThanOrEqual(stage.x);
  await expect(page.getByRole("checkbox", { name: "Person" })).toBeVisible();
});
