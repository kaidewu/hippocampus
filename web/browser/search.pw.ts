import { expect, test as base, type Locator, type Page } from "@playwright/test";
import type { SearchFacets, SearchResponse, SuggestedPage } from "../src/types/api.ts";
import { answer, small } from "./fixture.ts";

/** API requests other than the session check. Every test also fails on any page error. */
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
      await serve(page);
      await run(api);
      expect(errors).toEqual([]);
    },
    { auto: true },
  ],
});

const data = small();
const [first, second] = data.nodes as [(typeof data.nodes)[number], (typeof data.nodes)[number]];
const key = (handle: string) => handle.slice(2);

const invented = (n: number, name: string, alias: string | null = null): SuggestedPage => ({
  handle: data.nodes[n]!.handle,
  name,
  node_type: data.nodes[n]!.node_type,
  alias,
});
const ALPHA = invented(0, "Quorvel Alpha");
const BETA = invented(1, "Quorvel Beta");

async function serve(page: Page) {
  const results: SearchResponse = { nodes: [], docs: [], beyond_caps: 0, semantic: "on" };
  const facets: SearchFacets = { clients: [], langs: [] };
  await page.route("**/api/**", (route) => {
    const { pathname, searchParams } = new URL(route.request().url());
    if (pathname === "/api/search") return route.fulfill({ json: results });
    if (pathname === "/api/search/facets") return route.fulfill({ json: facets });
    const body = answer(data, pathname, searchParams);
    return body === undefined ? route.fulfill({ status: 404, json: { error: "not found" } }) : route.fulfill({ json: body });
  });
}

/** Answers lookups from a table; texts in `held` wait until released. */
async function lookups(page: Page, table: Record<string, SuggestedPage[]>, held: string[] = []) {
  const asked: string[] = [];
  const gates = new Map(
    held.map((q) => {
      let open = () => {};
      const opened = new Promise<void>((resolve) => (open = resolve));
      return [q, { opened, open }] as const;
    }),
  );
  await page.route("**/api/suggest?*", async (route) => {
    const q = new URL(route.request().url()).searchParams.get("q")!;
    asked.push(q);
    await gates.get(q)?.opened;
    await route.fulfill({ json: { pages: table[q] ?? [] } });
  });
  const release = async (q: string) => {
    const done = page.waitForEvent("requestfinished", (r) => new URL(r.url()).searchParams.get("q") === q);
    gates.get(q)!.open();
    await done;
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  };
  const arrived = (q: string) => expect.poll(() => asked).toContain(q);
  return { asked, arrived, release };
}

const field = (page: Page) => page.getByRole("combobox", { name: "Search pages and memories" });
const list = (page: Page) => page.getByRole("listbox", { name: "Suggested pages" });
const options = (page: Page) => list(page).getByRole("option");
/** Longer than the 150ms pause, for asserting that nothing happens. */
const quiet = (page: Page) => page.waitForTimeout(400);
const searches = (api: string[]) => api.filter((p) => p === "/api/search");

async function openList(page: Page, text = first.name) {
  await field(page).fill(text);
  await expect(list(page)).toBeVisible();
}

const boxes = async (page: Page, extra: string[]) =>
  Promise.all(
    [field(page), ...[".wiki-wordmark", ".wiki-nav", ".wiki-prefs", ...extra].map((s) => page.locator(s))].map(
      (l: Locator) => l.boundingBox(),
    ),
  );

test("a late first answer never replaces the second", async ({ page }) => {
  const server = await lookups(page, { quor: [ALPHA], quorv: [BETA] }, ["quor"]);
  await page.goto("/");
  await field(page).fill("quor");
  await server.arrived("quor");
  await field(page).fill("quorv");
  await expect(options(page)).toContainText([BETA.name]);
  await server.release("quor");
  await expect(options(page)).toHaveCount(1);
  await expect(options(page)).toContainText([BETA.name]);
});

test("an edit drops the old list while the next answer is pending", async ({ page }) => {
  const server = await lookups(page, { quor: [ALPHA], quorv: [BETA] }, ["quorv"]);
  await page.goto("/");
  await openList(page, "quor");
  await field(page).fill("quorv");
  await server.arrived("quorv");
  await expect(list(page)).toHaveCount(0);
  await server.release("quorv");
  await expect(options(page)).toContainText([BETA.name]);
});

for (const [where, path] of [["home", "/"], ["an article", `/nodes/${key(second.handle)}`]] as const) {
  test(`nothing moves when the list opens or closes on ${where}, and focus stays`, async ({ page }) => {
    await page.goto(path);
    if (path !== "/") await expect(page.getByRole("heading", { name: second.name, level: 1 })).toBeVisible();
    if (path !== "/") {
      await expect(page.getByText("No document you wrote is linked to this page yet.")).toBeVisible();
      await expect(page.getByRole("status")).toHaveCount(0);
      await page.waitForLoadState("networkidle");
    }
    const around = path === "/" ? [] : ["main"];
    await page.evaluate(() => document.fonts.ready);
    await field(page).focus();
    const before = await boxes(page, around);
    await openList(page, "i");
    expect(await boxes(page, around)).toEqual(before);
    for (const arrow of ["ArrowDown", "ArrowDown", "ArrowUp", "ArrowUp", "ArrowUp"]) {
      await field(page).press(arrow);
      await expect(field(page)).toBeFocused();
    }
    await field(page).press("Escape");
    await expect(list(page)).toHaveCount(0);
    expect(await boxes(page, around)).toEqual(before);
  });
}

test("Escape closes and keeps text and focus", async ({ page }) => {
  await page.goto("/");
  await openList(page);
  await field(page).press("Escape");
  await expect(list(page)).toHaveCount(0);
  await expect(field(page)).toHaveValue(first.name);
  await expect(field(page)).toBeFocused();
});

test("an answer released after Escape does not reopen the list", async ({ page }) => {
  const server = await lookups(page, { quor: [ALPHA] }, ["quor"]);
  await page.goto("/");
  await field(page).fill("quor");
  await server.arrived("quor");
  await field(page).press("Escape");
  await server.release("quor");
  await expect(list(page)).toHaveCount(0);
  await expect(field(page)).toHaveValue("quor");
  await expect(field(page)).toBeFocused();
});

test("Tab and an outside click close the list", async ({ page }) => {
  await page.goto("/");
  await openList(page);
  await field(page).press("Tab");
  await expect(list(page)).toHaveCount(0);
  await field(page).fill("");
  await openList(page);
  await page.mouse.click(10, 880);
  await expect(list(page)).toHaveCount(0);
  await expect(field(page)).not.toBeFocused();
});

test("Back with an open list closes it", async ({ page }) => {
  await page.goto("/");
  await openList(page);
  await options(page).first().click();
  await expect(page).toHaveURL(`/nodes/${key(first.handle)}`);
  await openList(page, second.name);
  await page.goBack();
  await expect(page).toHaveURL("/");
  await expect(list(page)).toHaveCount(0);
  await quiet(page);
  await expect(list(page)).toHaveCount(0);
});

async function expectArticle(page: Page, api: string[]) {
  await expect(page).toHaveURL(`/nodes/${key(first.handle)}`);
  await expect(page.getByRole("heading", { name: first.name, level: 1 })).toBeVisible();
  await expect(field(page)).toHaveValue("");
  await expect(field(page)).not.toBeFocused();
  await expect(list(page)).toHaveCount(0);
  expect(searches(api)).toEqual([]);
}

test("a click opens the page, and the list survives mousedown", async ({ page, api }) => {
  await page.goto("/");
  await openList(page);
  await options(page).first().hover();
  await page.mouse.down();
  await quiet(page);
  await expect(list(page)).toBeVisible();
  await expect(field(page)).toBeFocused();
  await page.mouse.up();
  await expectArticle(page, api);
});

test("arrows plus Enter open the page", async ({ page, api }) => {
  await page.goto("/");
  await openList(page);
  await field(page).press("ArrowDown");
  await expect(options(page).first()).toHaveAttribute("aria-selected", "true");
  await field(page).press("Enter");
  await expectArticle(page, api);
});

test.describe("touch", () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

  test("a tap opens the page", async ({ page, api }) => {
    await page.goto("/");
    await openList(page);
    await options(page).first().tap();
    await expectArticle(page, api);
  });
});

test("a mouse resting where the list opens does not change Enter", async ({ page }) => {
  await page.goto("/");
  await openList(page);
  const box = (await options(page).first().boundingBox())!;
  await field(page).press("Escape");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await field(page).fill("");
  await openList(page);
  await expect.poll(() => options(page).first().evaluate((el) => el.matches(":hover"))).toBe(true);
  await expect(list(page).locator('[aria-selected="true"]')).toHaveCount(0);
  await field(page).press("Enter");
  await expect(page).toHaveURL(`/search?q=${first.name}`);
});

test("after a failed lookup, Enter still reaches results", async ({ page, api }) => {
  await page.route("**/api/suggest?*", (route) => route.fulfill({ status: 500, json: { error: "internal" } }));
  await page.goto("/");
  const failed = page.waitForResponse((r) => r.status() === 500);
  await field(page).fill("quor");
  await failed;
  await quiet(page);
  await expect(list(page)).toHaveCount(0);
  expect(api.filter((p) => p === "/api/suggest")).toHaveLength(1);
  await field(page).press("Enter");
  await expect(page).toHaveURL("/search?q=quor");
  await expect(page.getByText("Nothing matches “quor”", { exact: false })).toBeVisible();
  expect(searches(api)).toHaveLength(1);
});

const LONG = [
  invented(0, "Quorvel Brinwick of the Seventh Lantern Orchard and Its Quiet Northern Annex"),
  invented(1, `Quorvel${"zephundo".repeat(12)}`),
  invented(2, "Quorvel Mimora", `Velquor${"taspiel".repeat(10)}`),
];

test.describe("320px", () => {
  test.use({ viewport: { width: 320, height: 640 } });

  for (const [where, path] of [["home", "/"], ["an article", `/nodes/${key(second.handle)}`]] as const) {
    test(`long names wrap, rows are tall and nothing scrolls sideways on ${where}`, async ({ page }) => {
      await lookups(page, { quor: LONG });
      await page.goto(path);
      await openList(page, "quor");
      await page.evaluate(() => document.fonts.ready);
      for (const row of await options(page).all()) expect((await row.boundingBox())!.height).toBeGreaterThanOrEqual(44);
      for (const name of await list(page).locator(".wiki-suggestion-name").all().then((n) => n.slice(0, 2))) {
        expect(await name.evaluate((el) => el.getClientRects()[0]!.height / parseFloat(getComputedStyle(el).lineHeight))).toBeGreaterThan(1.5);
      }
      expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(320);
      expect(await list(page).evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
    });
  }
});

const MANY = Array.from({ length: 8 }, (_, n) => invented(n, `Quorvel ${n} of the Seventh Lantern Orchard and Its Quiet Northern Annex`));

for (const [width, height] of [[320, 640], [1280, 800]] as const) {
  test.describe(`overflowing list at ${width}x${height}`, () => {
    test.use({ viewport: { width, height } });

    test("ends inside the window, and arrows scroll only the list", async ({ page }) => {
      await lookups(page, { quor: MANY });
      await page.goto("/");
      await page.evaluate(() => document.fonts.ready);
      await openList(page, "quor");
      expect(await list(page).evaluate((el) => el.scrollHeight - el.clientHeight)).toBeGreaterThan(0);
      const bottom = async () => {
        const box = (await list(page).boundingBox())!;
        return box.y + box.height;
      };
      expect(await bottom()).toBeLessThanOrEqual(height);
      const at = () => page.evaluate(() => window.scrollY);
      const [scrolled, before] = [await at(), await field(page).boundingBox()];
      await field(page).press("ArrowUp");
      const last = options(page).last();
      await expect(last).toHaveAttribute("aria-selected", "true");
      await expect(last).toBeInViewport({ ratio: 0.99 });
      expect(await at()).toBe(scrolled);
      expect(await field(page).boundingBox()).toEqual(before);
      expect(await bottom()).toBeLessThanOrEqual(height);
      const name = (await last.locator(".wiki-suggestion-name").boundingBox())!;
      const badge = (await last.locator(".type-badge").boundingBox())!;
      expect(badge.x).toBeGreaterThanOrEqual(name.x + name.width);
      expect(Math.abs(badge.y - name.y)).toBeLessThan(8);
    });
  });
}

test.describe("short window", () => {
  test.use({ viewport: { width: 320, height: 400 } });

  test("an arrow never scrolls the page back to the list", async ({ page }) => {
    await lookups(page, { quor: MANY });
    await page.goto(`/nodes/${key(second.handle)}`);
    await expect(page.getByText("No document you wrote is linked to this page yet.")).toBeVisible();
    await openList(page, "quor");
    const top = (await list(page).boundingBox())!.y;
    await page.evaluate((y) => window.scrollBy(0, y), top + 60);
    const scrolled = await page.evaluate(() => window.scrollY);
    expect((await list(page).boundingBox())!.y).toBeLessThan(0);
    await field(page).press("ArrowDown");
    await expect(options(page).first()).toHaveAttribute("aria-selected", "true");
    expect(await page.evaluate(() => window.scrollY)).toBe(scrolled);
  });
});

const from = (page: Page) => page.getByLabel("From", { exact: true });
const pagesResults = (page: Page) => page.locator(".result-sections section").first();
const documentResults = (page: Page) => page.locator(".result-sections section").last();
const param = (page: Page, name: string) => new URL(page.url()).searchParams.get(name);

test.describe("search view", () => {
  test.beforeEach(async ({ page }) => {
    await page.route("**/api/search**", (route) => {
      const { pathname, searchParams } = new URL(route.request().url());
      return route.fulfill({ json: answer(data, pathname, searchParams) });
    });
  });

  async function results(page: Page, query = "q=quor") {
    await page.goto(`/search?${query}`);
    await expect(page.locator("p[role=status]")).toContainText("source document");
  }

  async function leave(page: Page) {
    for (let i = 0; i < 6; i++) await page.keyboard.press("Tab");
    await expect(from(page)).not.toBeFocused();
  }

  /** The segment order follows the browser's own locale, which `locale` does not change. */
  async function dayFirst(page: Page) {
    await page.evaluate(() => document.body.append(Object.assign(document.createElement("input"), { type: "date", id: "probe" })));
    const probe = page.locator("#probe");
    await probe.focus();
    await page.keyboard.type("01022000");
    const value = await probe.inputValue();
    await probe.evaluate((el) => el.remove());
    expect(["2000-01-02", "2000-02-01"]).toContain(value);
    return value === "2000-02-01";
  }

  /** Focuses the first segment and returns the keys for March 14 up to the year. */
  async function march14(page: Page) {
    const keys = (await dayFirst(page)) ? "1403" : "0314";
    await from(page).focus();
    return keys;
  }

  test("typing a date runs one search", async ({ page, api }) => {
    await results(page);
    const before = searches(api).length;
    await page.keyboard.type(`${await march14(page)}2026`);
    await expect(page).toHaveURL("/search?q=quor&from=2026-03-14");
    await expect(from(page)).toHaveValue("2026-03-14");
    await quiet(page);
    expect(searches(api)).toHaveLength(before + 1);
    await expect(page.getByRole("alert")).toHaveCount(0);
  });

  test("a half-typed date searches nothing and is undone on blur", async ({ page, api }) => {
    await results(page);
    const before = searches(api).length;
    await page.keyboard.type(`${await march14(page)}20`);
    await expect(from(page)).toHaveValue("0020-03-14");
    await leave(page);
    await quiet(page);
    expect(searches(api)).toHaveLength(before);
    await expect(page).toHaveURL("/search?q=quor");
    await expect(from(page)).toHaveValue("");
    expect(await from(page).evaluate((el: HTMLInputElement) => el.validity.badInput)).toBe(false);

    await from(page).focus();
    await page.keyboard.type("03");
    expect(await from(page).evaluate((el: HTMLInputElement) => el.validity.badInput)).toBe(true);
    await leave(page);
    expect(await from(page).evaluate((el: HTMLInputElement) => el.validity.badInput)).toBe(false);
    expect(searches(api)).toHaveLength(before);
  });

  test("erasing one segment of an applied date keeps the filter and restores it", async ({ page, api }) => {
    await results(page, "q=quor&from=2026-01-14");
    const before = searches(api).length;
    await from(page).focus();
    await page.keyboard.press("Backspace");
    await expect(from(page)).toHaveValue("");
    await leave(page);
    await quiet(page);
    await expect(from(page)).toHaveValue("2026-01-14");
    await expect(page).toHaveURL("/search?q=quor&from=2026-01-14");
    expect(searches(api)).toHaveLength(before);
    await expect(page.getByRole("alert")).toHaveCount(0);
  });

  test("arrow steps in a date leave one history entry", async ({ page }) => {
    await results(page, "q=quor&from=2026-03-14");
    const steps = (await dayFirst(page)) ? ["2026-03-15", "2026-03-16", "2026-03-17"] : ["2026-04-14", "2026-05-14", "2026-06-14"];
    await from(page).focus();
    for (const value of steps) {
      await page.keyboard.press("ArrowUp");
      await expect(from(page)).toHaveValue(value);
      await expect.poll(() => param(page, "from")).toBe(value);
    }
    await page.goBack();
    await expect(page).toHaveURL("/search?q=quor&from=2026-03-14");
    await expect(from(page)).toHaveValue("2026-03-14");
  });

  test("Back and Forward walk through two filters", async ({ page }) => {
    await results(page);
    const type = page.getByLabel("Type");
    const author = page.getByLabel("Written by");
    await type.selectOption("Place");
    await expect(page).toHaveURL("/search?q=quor&type=Place");
    await author.selectOption("agent");
    await expect(page).toHaveURL("/search?q=quor&type=Place&author=agent");

    const step = async (url: string, kind: string, by: string, docs: number) => {
      await expect(page).toHaveURL(url);
      await expect(type).toHaveValue(kind);
      await expect(author).toHaveValue(by);
      await expect(documentResults(page).locator(".result-row")).toHaveCount(docs);
      await expect(field(page)).toHaveValue("quor");
    };
    await step("/search?q=quor&type=Place&author=agent", "Place", "agent", 1);
    await page.goBack();
    await step("/search?q=quor&type=Place", "Place", "", 3);
    await page.goBack();
    await step("/search?q=quor", "", "", 3);
    await expect(pagesResults(page).locator(".result-row")).not.toHaveCount(0);
    await page.goForward();
    await step("/search?q=quor&type=Place", "Place", "", 3);
    await page.goForward();
    await step("/search?q=quor&type=Place&author=agent", "Place", "agent", 1);
  });

  test("a document hit opens the reader and Back returns to the results", async ({ page }) => {
    await results(page, "q=lantern&author=user");
    await expect(pagesResults(page)).toContainText("No matching pages.");
    const listed = await documentResults(page).locator(".result-row").allInnerTexts();
    await documentResults(page).getByRole("link", { name: "2026-03-14 Journal" }).click();
    await expect(page).toHaveURL("/docs/q7m2ka");
    await expect(page.getByRole("article")).toContainText("lantern stayed lit");
    await page.goBack();
    await expect(page).toHaveURL("/search?q=lantern&author=user");
    await expect(documentResults(page).locator(".result-row")).toHaveText(listed, { useInnerText: true });
  });

  test.describe("320px", () => {
    test.use({ viewport: { width: 320, height: 640 } });

    test("long names, a long client and the lens never scroll sideways", async ({ page }) => {
      const client = "invented-assistant-with-a-rather-long-client-name-for-wrapping";
      const name = `Quorvel${"zephundo".repeat(12)}`;
      await page.route("**/api/search?*", (route) => {
        const body = answer(data, "/api/search", new URL(route.request().url()).searchParams) as SearchResponse;
        body.nodes = [{ handle: first.handle, name, node_type: first.node_type, aliases: [name], summary: name }];
        body.docs.forEach((d) => (d.node_names = [name]));
        return route.fulfill({ json: body });
      });
      const fits = async () => {
        await expect(page.getByRole("region", { name: "Agent Lens" })).toBeVisible();
        await expect(pagesResults(page).getByRole("link", { name })).toBeVisible();
        await expect(documentResults(page).getByText(`Saved from ${client}`)).toBeVisible();
        // The root clips overflow, so only the body reports the real content width.
        expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(320);
      };
      await results(page);
      await page.evaluate(() => document.fonts.ready);
      await fits();
      await page.getByLabel("Client").selectOption(client);
      await expect(page).toHaveURL(`/search?q=quor&client=${client}`);
      await fits();
    });
  });
});
