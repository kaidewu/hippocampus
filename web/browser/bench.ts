// Same-device comparison: node browser/bench.ts <before-dist> <after-dist>
import { resolve } from "node:path";
import type { AddressInfo } from "node:net";
import { chromium, type Browser, type Page } from "@playwright/test";
import { framesDuring, installProbe, now, readProbe } from "./probe.ts";
import { startServer } from "./server.ts";

const RUNS = 5;
const RATES = [1, 4];
const SETTLE_MS = 6500;

type Sample = Record<string, number>;

const percentile = (values: number[], p: number) => [...values].sort((a, b) => a - b)[Math.max(0, Math.ceil(p * values.length) - 1)] ?? NaN;

/** Frame work and longest task while `act` runs. Only painted frames count, so a loop that never pauses is not flattered. */
async function measure(page: Page, label: string, act: () => Promise<unknown>, ticksOnly = false): Promise<Sample> {
  const from = page.url() === "about:blank" ? 0 : await now(page);
  await act();
  const { work, longest } = await page.evaluate(
    ([since, moved]) => ({
      work: window.__probe.frames.filter((f) => f.at >= since && (moved ? f.moved : f.painted)).map((f) => f.work),
      longest: Math.max(0, ...window.__probe.longTasks.filter((t) => t.at >= since).map((t) => t.ms)),
    }),
    [from, ticksOnly] as const,
  );
  return { [`${label} p50 ms`]: percentile(work, 0.5), [`${label} p95 ms`]: percentile(work, 0.95), [`${label} longest task ms`]: longest };
}

async function open(browser: Browser, base: string, rate: number, reduced: boolean) {
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    deviceScaleFactor: 2,
    colorScheme: "light",
    reducedMotion: reduced ? "reduce" : "no-preference",
  });
  const page = await context.newPage();
  const requests: string[] = [];
  page.on("request", (r) => {
    const { pathname } = new URL(r.url());
    if (pathname.startsWith("/api/")) requests.push(pathname);
  });
  page.on("pageerror", (e) => console.error(`page error: ${e.message}`));
  await page.addInitScript(installProbe);
  const cdp = await context.newCDPSession(page);
  await cdp.send("Emulation.setCPUThrottlingRate", { rate });
  const load = () => page.goto(`${base}/graph`).then(() => page.waitForTimeout(SETTLE_MS));
  return { context, page, requests, load };
}

const hidePeople = (page: Page) => async () => {
  await page.getByRole("checkbox", { name: "Person" }).uncheck();
  await page.waitForTimeout(SETTLE_MS);
};

async function run(browser: Browser, base: string, rate: number): Promise<Sample> {
  const { context, page, requests, load } = await open(browser, base, rate, false);
  const settle = await measure(page, "settle", load, true);
  const fit = (await readProbe(page)).zoom;
  const idle = await framesDuring(page, 2000);
  const box = (await page.locator(".graph-canvas canvas").boundingBox())!;
  const bottom = Math.min(box.y + box.height, page.viewportSize()!.height) - 20;
  const pan = await measure(page, "pan", async () => {
    await page.mouse.move(box.x + 20, bottom);
    await page.mouse.down();
    for (let i = 1; i <= 60; i++) {
      await page.mouse.move(box.x + 20 + i * 4, bottom - i * 2);
      await page.waitForTimeout(16);
    }
    await page.mouse.up();
  });
  const zoom = await measure(page, "zoom", async () => {
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    for (let i = 0; i < 40; i++) {
      await page.mouse.wheel(0, i < 20 ? -60 : 60);
      await page.waitForTimeout(32);
    }
  });
  const filter = await measure(page, "filter", hidePeople(page));
  const graphRequests = requests.filter((r) => r === "/api/graph").length;
  await context.close();

  const still = await open(browser, base, rate, true);
  const reducedLoad = await measure(still.page, "reduced load", still.load);
  const reducedFilter = await measure(still.page, "reduced filter", hidePeople(still.page));
  await still.context.close();

  return {
    ...settle,
    ...pan,
    ...zoom,
    ...filter,
    "reduced load longest task ms": reducedLoad["reduced load longest task ms"]!,
    ...reducedFilter,
    "fit zoom": fit,
    "idle frames in 2s": idle,
    "/api/graph requests": graphRequests,
    "all API requests": requests.length,
  };
}

const [before, after] = process.argv.slice(2);
if (!before || !after) throw new Error("usage: node browser/bench.ts <before-dist> <after-dist>");

const servers = await Promise.all([before, after].map((dist) => startServer({ dist: resolve(dist), port: 0 })));
const bases = servers.map((s) => `http://127.0.0.1:${(s.address() as AddressInfo).port}`);
const browser = await chromium.launch({ channel: "chrome" });
try {
  const columns: Sample[] = [];
  const headers: string[] = [];
  for (const rate of RATES) {
    const samples: Sample[][] = [[], []];
    for (let i = 0; i < RUNS; i++) {
      for (const [build, base] of bases.entries()) {
        samples[build]!.push(await run(browser, base, rate));
        console.error(`${rate}x run ${i + 1}/${RUNS} ${build ? "after" : "before"} done`);
      }
    }
    for (const [build, runs] of samples.entries()) {
      headers.push(`${build ? "after" : "before"} ${rate}x`);
      columns.push(Object.fromEntries(Object.keys(runs[0]!).map((k) => [k, percentile(runs.map((r) => r[k]!), 0.5)])));
    }
  }
  console.log(`| median of ${RUNS} runs | ${headers.join(" | ")} |\n|---|${headers.map(() => "---|").join("")}`);
  for (const key of Object.keys(columns[0]!)) {
    console.log(`| ${key} | ${columns.map((c) => Number(c[key]!.toFixed(key === "fit zoom" ? 3 : 1))).join(" | ")} |`);
  }
} finally {
  await browser.close();
  servers.forEach((s) => s.close());
}
