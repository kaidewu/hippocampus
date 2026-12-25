import { expect, test as base, type Page } from "@playwright/test";
import { contrastRatio } from "../src/lib/contrast.ts";
import { answer, chain, type Dataset } from "./fixture.ts";
import { framesDuring, installProbe, nodePositions, readProbe, settled } from "./probe.ts";
import { SURFACES } from "./surfaces.ts";

/** Every test also fails on any page error. */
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

const SHIELD = ["The wiki is hidden", "This only covers the screen. You are still signed in, and any screen sharing keeps running.", "Show the wiki"].join(" ");
const shield = (page: Page) => page.getByRole("dialog", { name: "The wiki is hidden" });
const flat = (text: string) => text.replace(/\s+/g, " ").trim();
const where = (page: Page) => page.evaluate(() => location.pathname + location.search);
const scrollY = (page: Page) => page.evaluate(() => window.scrollY);
const shortcut = (page: Page) => page.keyboard.press("Alt+Shift+KeyH");
const control = (page: Page) => page.getByRole("button", { name: "Hide the wiki" }).last();
const search = (page: Page) => page.getByRole("combobox", { name: "Search pages and memories" });
const content = (page: Page, url: string, text: string) =>
  url === "/" ? search(page) : url === "/login" ? page.getByLabel(text) : page.getByText(text).filter({ visible: true }).first();

async function hidden(page: Page) {
  await expect(shield(page)).toBeVisible();
  expect(flat(await page.evaluate(() => document.body.innerText))).toBe(SHIELD);
  const tree = await page.locator("body").ariaSnapshot();
  const named = tree.split("\n").filter((line) => /- (heading|link|button|combobox|textbox|dialog|img|list|table|group)\b/.test(line));
  expect(named.length, tree).toBe(3);
  expect(await where(page)).toBe("/");
}

async function restore(page: Page) {
  await page.getByRole("button", { name: "Show the wiki" }).click();
  await expect(shield(page)).toHaveCount(0);
}

async function serve(page: Page, data: Dataset) {
  await page.route("**/api/**", (route) => {
    const url = new URL(route.request().url());
    const body = answer(data, url.pathname, url.searchParams);
    return body === undefined ? route.fulfill({ status: 404, json: { error: "not found" } }) : route.fulfill({ json: body });
  });
}

const loggedOut = (page: Page) => page.route("**/api/session", (route) => route.fulfill({ status: 401, json: { error: "unauthorized" } }));

for (const [name, { url, text }] of Object.entries({ ...SURFACES, "not found": { url: "/nowhere", text: "Page not found" } })) {
  test(`${name}: hidden whole and restored as it was`, async ({ page }) => {
    if (url === "/login") await loggedOut(page);
    await page.goto(url);
    await expect(content(page, url, text)).toBeVisible();
    const address = await where(page);
    const title = await page.title();
    await shortcut(page);
    await hidden(page);
    await expect(content(page, url, text)).toBeHidden();
    expect(await page.title()).toBe(title);
    for (let i = 0; i < 10; i++) {
      await page.keyboard.press("Tab");
      expect(await page.evaluate(() => !document.activeElement?.closest("body > :not(.privacy-screen)"))).toBe(true);
    }
    await restore(page);
    await expect(content(page, url, text)).toBeVisible();
    expect(await where(page)).toBe(url === "/login" ? "/login" : address);
  });
}

const data = chain();
const nodeB = data.nodes.find((n) => n.name === "Node B")!;
const article = `/nodes/${nodeB.handle.slice(2)}`;

async function pathOnGraph(page: Page) {
  await page.getByRole("button", { name: "Find a path between two pages" }).click();
  for (const [label, name, end] of [["From", "Node A", "from"], ["To", "Node B", "to"]] as const) {
    await page.getByLabel(label, { exact: true }).fill(name);
    await page.locator(`.graph-path-end[data-end="${end}"] li button`).first().click();
  }
}

interface Overlay {
  name: string;
  open: (page: Page) => Promise<void>;
  /** Still there after restore; absent for surfaces that close. */
  kept?: (page: Page) => ReturnType<Page["getByRole"]>;
  closed?: (page: Page) => ReturnType<Page["getByRole"]>;
}

const sourceDialog = (page: Page) => page.getByRole("dialog", { name: "Source of this relationship" });
const OPENED: Overlay[] = [
  {
    name: "search with the list open",
    open: async (page) => {
      await page.goto("/");
      await search(page).fill("Node");
      await expect(page.getByRole("listbox")).toBeVisible();
    },
    closed: (page) => page.getByRole("listbox"),
  },
  {
    name: "a scrolled reader",
    open: async (page) => {
      await page.setViewportSize({ width: 390, height: 420 });
      await page.goto(article);
      await expect(page.getByRole("heading", { level: 1, name: "Node B" })).toBeVisible();
      await page.waitForLoadState("networkidle");
      await page.evaluate(() => window.scrollTo(0, 300));
    },
  },
  {
    name: "the More menu",
    open: async (page) => {
      await page.goto("/persona");
      await page.locator(".wiki-more").click();
      await expect(page.getByRole("link", { name: "Activity" })).toBeVisible();
    },
    closed: (page) => page.getByRole("link", { name: "Activity" }),
  },
  {
    name: "the inspector on the graph",
    open: async (page) => {
      await page.goto("/graph");
      await pathOnGraph(page);
      await page.getByRole("button", { name: "Source: Node A related to Node B" }).click();
      await expect(sourceDialog(page).locator("blockquote")).toBeVisible();
    },
    kept: sourceDialog,
  },
  {
    name: "the inspector on an article",
    open: async (page) => {
      await page.goto(article);
      await page.getByRole("button", { name: "Source: Node C friend of Node B" }).click();
      await expect(sourceDialog(page).locator("blockquote")).toBeVisible();
    },
    kept: sourceDialog,
  },
  {
    name: "the revoke dialog",
    open: async (page) => {
      await page.goto("/settings");
      await page.getByRole("button", { name: "Revoke Invented desk" }).click();
    },
    kept: (page) => page.getByRole("dialog", { name: /Invented desk/ }),
  },
  {
    name: "the expanded map",
    open: async (page) => {
      await page.goto(article);
      await page.getByRole("button", { name: "Expand map" }).click();
    },
    kept: (page) => page.getByRole("dialog", { name: "Nearby pages" }),
  },
];

for (const { name, open, kept, closed } of OPENED) {
  for (const trigger of ["shortcut", "control"] as const) {
    test(`${name}: the ${trigger} hides it`, async ({ page }) => {
      await serve(page, data);
      await open(page);
      const before = { address: await where(page), scroll: await scrollY(page) };
      if (trigger === "shortcut") await shortcut(page);
      else await control(page).click();
      await hidden(page);
      await restore(page);
      expect(await where(page)).toBe(before.address);
      await expect.poll(() => scrollY(page)).toBe(before.scroll);
      if (closed) await expect(closed(page)).toBeHidden();
      if (kept) {
        await expect(kept(page)).toBeVisible();
        await page.keyboard.press("Escape");
        await expect(kept(page)).toHaveCount(0);
      }
    });
  }
}

test("a link preview whose timer ends after hiding stays hidden", async ({ page }) => {
  await serve(page, data);
  await page.goto(article);
  const link = page.locator("main a", { hasText: "Node C" }).first();
  await expect(link).toBeAttached();
  await shortcut(page);
  // A pointer that was already on its way: the open timer starts and ends under the cover.
  await link.dispatchEvent("pointerover", { pointerType: "mouse" });
  await link.dispatchEvent("pointerenter", { pointerType: "mouse" });
  await page.waitForTimeout(1000);
  await expect(page.locator(".link-preview")).toHaveCount(1);
  await hidden(page);
});

test("a read delayed by two seconds stays hidden", async ({ page }) => {
  await page.route("**/api/persona", async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 2000));
    await route.fallback();
  });
  await page.goto("/persona");
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  await shortcut(page);
  await page.waitForTimeout(3000);
  await expect(page.locator(".persona-text").first()).toBeAttached();
  await hidden(page);
});

test("wheel, Back, Forward and three quick Backs change nothing", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 600 });
  await page.goto("/");
  for (const q of ["Little", "quorin"]) {
    await search(page).fill(q);
    await search(page).press("Enter");
    await expect(page).toHaveURL(new RegExp(`q=${q}`));
  }
  await page.getByRole("link", { name: "Index" }).click();
  await expect(page.locator(".data-table .result-title").first()).toBeVisible();
  await search(page).fill("typed and kept");
  await page.evaluate(() => window.scrollTo(0, 700));
  const before = { address: await where(page), scroll: await scrollY(page) };
  expect(before.scroll).toBe(700);
  await shortcut(page);
  await page.mouse.wheel(0, 900);
  for (const step of [() => history.back(), () => history.forward(), () => { history.back(); history.back(); history.back(); }]) {
    await page.evaluate(step);
    await page.waitForTimeout(500);
    await hidden(page);
  }
  await restore(page);
  expect(await where(page)).toBe(before.address);
  await expect.poll(() => scrollY(page)).toBe(before.scroll);
  await expect(search(page)).toHaveValue("typed and kept");
  await page.evaluate(() => history.back());
  await expect(page).toHaveURL(/q=quorin/);
});

test("graph: Focus, path, camera and requests are as they were", async ({ page }) => {
  await page.addInitScript(installProbe);
  await serve(page, data);
  const asked: string[] = [];
  page.on("request", (r) => new URL(r.url()).pathname.startsWith("/api/") && asked.push(new URL(r.url()).pathname));
  await page.goto("/graph?hide=Theme");
  await page.getByLabel("Find on this map").fill("Node A");
  await page.locator(".graph-side .graph-find li button").first().click();
  await page.getByRole("button", { name: "Focus on this page" }).click();
  await pathOnGraph(page);
  await settled(page);
  const camera = async () => {
    const { zoom, offset, wide } = await readProbe(page);
    return { zoom, offset, wide, nodes: await nodePositions(page) };
  };
  const before = await camera();
  const reads = asked.filter((p) => p !== "/api/session").length;
  const snapshot = await page.locator("main").innerText();
  await shortcut(page);
  await hidden(page);
  await page.waitForTimeout(10_000);
  expect(await framesDuring(page, 2000)).toBe(0);
  await restore(page);
  await settled(page);
  expect(await camera()).toEqual(before);
  expect(await page.locator("main").innerText()).toBe(snapshot);
  expect(asked.filter((p) => p !== "/api/session")).toHaveLength(reads);
});

for (const back of [false, true]) {
  test(`reload while hidden${back ? ", then Back" : ""}: hidden from the first frame`, async ({ page }) => {
    await page.addInitScript(() => {
      Object.assign(window, { __leaks: 0 });
      const look = () => {
        const covered = document.documentElement.hasAttribute("data-concealed");
        if (!covered && sessionStorage.getItem("hippocampus:concealed") && document.getElementById("root")?.childElementCount) {
          (window as unknown as { __leaks: number }).__leaks++;
        }
        requestAnimationFrame(look);
      };
      requestAnimationFrame(look);
    });
    await page.goto("/persona");
    await search(page).fill("quorin");
    await search(page).press("Enter");
    await expect(page).toHaveURL(/q=quorin/);
    await shortcut(page);
    await page.reload();
    await hidden(page);
    if (back) {
      await page.evaluate(() => history.back());
      await page.waitForTimeout(500);
      await hidden(page);
    }
    expect(await page.evaluate(() => (window as unknown as { __leaks: number }).__leaks)).toBe(0);
    await restore(page);
    expect(await where(page)).toBe("/search?q=quorin");
    await expect(page.getByText("quorin lantern").first()).toBeVisible();
  });
}

test("expiry: cached content never shows before login", async ({ page }) => {
  await page.goto("/persona");
  await expect(page.getByText("invented printmaker")).toBeVisible();
  await shortcut(page);
  await page.route("**/api/**", (route) => route.fulfill({ status: 401, json: { error: "unauthorized" } }));
  await page.evaluate(() => {
    const seen = { frames: 0 };
    Object.assign(window, { __seen: seen });
    const look = () => {
      if (document.body.innerText.includes("invented printmaker")) seen.frames++;
      requestAnimationFrame(look);
    };
    look();
  });
  await page.getByRole("button", { name: "Show the wiki" }).click();
  await expect(page.getByLabel("Admin password")).toBeFocused();
  await page.waitForTimeout(500);
  expect(await page.evaluate(() => (window as unknown as { __seen: { frames: number } }).__seen.frames)).toBe(0);
  expect(await where(page)).toBe("/login");
});

test("offline: stays hidden, and works once online again", async ({ page, context }) => {
  await page.goto("/persona");
  await expect(page.getByText("invented printmaker")).toBeVisible();
  await shortcut(page);
  await context.setOffline(true);
  await page.getByRole("button", { name: "Show the wiki" }).click();
  await expect(page.getByRole("alert")).toHaveText("Could not confirm your session. The wiki stays hidden. Try again.");
  await expect(page.getByText("invented printmaker")).toBeHidden();
  await context.setOffline(false);
  await restore(page);
  await expect(page.getByText("invented printmaker")).toBeVisible();
});

for (const width of [320, 385, 390, 480, 600, 640, 1130, 1440]) {
  test(`${width}px: the control stays in reach and covers no header control`, async ({ page }) => {
    await page.setViewportSize({ width, height: 640 });
    for (const url of ["/", SURFACES["/nodes/$key"]!.url, "/library"]) {
      await page.goto(url);
      await expect(page.getByRole("banner")).toBeVisible();
      const clash = await page.evaluate(() => {
        const own = document.querySelector(".wiki-header .privacy-button")!.getBoundingClientRect();
        const others = [...document.querySelectorAll(".wiki-header :is(a, button, input)")].filter((e) => !e.matches(".privacy-button") && e.getClientRects().length);
        return others.filter((e) => {
          const r = e.getBoundingClientRect();
          return r.left < own.right - 0.5 && r.right > own.left + 0.5 && r.top < own.bottom - 0.5 && r.bottom > own.top + 0.5;
        }).map((e) => e.outerHTML.slice(0, 80));
      });
      expect(clash, url).toEqual([]);
      if (url !== "/") {
        const top = async (selector: string) => (await page.locator(selector).boundingBox())!.y;
        expect(await top(".wiki-prefs"), url).toBe(await top(".wiki-brand"));
      }
      await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
      const box = (await control(page).boundingBox())!;
      expect(box.width).toBeGreaterThanOrEqual(44);
      expect(box.height).toBeGreaterThanOrEqual(44);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
      expect(box.y).toBeGreaterThanOrEqual(0);
      expect(box.y + box.height).toBeLessThanOrEqual(640);
      expect(await page.evaluate(() => document.body.scrollWidth)).toBeLessThanOrEqual(width);
    }
  });
}

test("the cover reads at 4.5:1 in every palette, both modes and forced colors", async ({ page }) => {
  await page.goto("/persona");
  await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  await shortcut(page);
  const pairs = () =>
    page.evaluate(() => {
      const context = document.createElement("canvas").getContext("2d", { willReadFrequently: true })!;
      const hex = (color: string) => {
        context.fillStyle = color;
        context.fillRect(0, 0, 1, 1);
        return "#" + [...context.getImageData(0, 0, 1, 1).data.slice(0, 3)].map((v) => v.toString(16).padStart(2, "0")).join("");
      };
      const cover = document.querySelector(".privacy-screen")!;
      return ["h1", "p", "button"].map((tag) => {
        const element = cover.querySelector(tag)!;
        const own = getComputedStyle(element).backgroundColor;
        const behind = own.startsWith("rgba") && own.endsWith(", 0)") ? getComputedStyle(cover).backgroundColor : own;
        return [hex(getComputedStyle(element).color), hex(behind)] as const;
      });
    });
  for (const forced of ["none", "active"] as const) {
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ forcedColors: forced, colorScheme: scheme });
      for (const palette of ["synapse", "grove", "echo", "tide", "graphite"]) {
        await page.evaluate(([p, s]) => Object.assign(document.documentElement.dataset, { palette: p, scheme: s }), [palette, scheme] as const);
        await page.mouse.move(0, 0);
        for (const [ink, paper] of await pairs()) expect(contrastRatio(ink, paper), `${palette} ${scheme} ${forced} ${ink} ${paper}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  }
});

test("a preview the pointer opened closes and stays closed", async ({ page }) => {
  await serve(page, data);
  await page.goto(article);
  await page.locator("main a", { hasText: "Node C" }).first().hover();
  await expect(page.locator(".link-preview")).toBeVisible();
  await shortcut(page);
  await hidden(page);
  await page.waitForTimeout(500);
  await restore(page);
  await expect(page.locator(".link-preview")).toHaveCount(0);
});

/** Scrolls in steps shorter than the control and lists what meets its box by over 1px (hanging spaces do). */
const underControl = () => {
  const own = [...document.querySelectorAll(".wiki-header .privacy-button")][0]!;
  const found = new Set<string>();
  const controls = "a[href], button, input, select, textarea, summary, canvas, [tabindex]:not([tabindex='-1']), [role='button'], [role='option']";
  const rects = (): [string, DOMRect][] => {
    const all: [string, DOMRect][] = [];
    for (const el of document.querySelectorAll(controls)) {
      if (el !== own && el.checkVisibility({ visibilityProperty: true })) all.push([el.outerHTML.slice(0, 90), el.getBoundingClientRect()]);
    }
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walk.nextNode(); node; node = walk.nextNode()) {
      let el = node.parentElement;
      if (!node.textContent!.trim() || !el!.checkVisibility({ visibilityProperty: true })) continue;
      while (el && getComputedStyle(el).clipPath !== "inset(50%)") el = el.parentElement;
      if (el) continue; // screen-reader-only text paints nothing
      const range = document.createRange();
      range.selectNodeContents(node);
      for (const rect of range.getClientRects()) all.push([`text "${node.textContent!.trim().slice(0, 40)}"`, rect]);
    }
    return all;
  };
  const end = document.documentElement.scrollHeight - innerHeight;
  for (let y = 0; y < end + 32; y += 32) {
    scrollTo({ top: Math.min(y, end), behavior: "instant" });
    const box = own.getBoundingClientRect();
    if (box.top < 0 || box.bottom > innerHeight || box.right > innerWidth) found.add("control off screen");
    if (!own.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2))) found.add("control covered");
    for (const [name, r] of rects()) {
      if (r.width > 1 && r.height > 1 && r.right > box.left + 1 && r.left < box.right - 1 && r.bottom > box.top + 1 && r.top < box.bottom - 1) found.add(name);
    }
  }
  return [...found];
};

for (const width of [320, 390, 1280]) {
  test(`${width}px: nothing is ever under the hide control`, async ({ page }) => {
    test.setTimeout(180_000);
    await page.setViewportSize({ width, height: 640 });
    for (const [name, { url, text }] of Object.entries(SURFACES)) {
      if (url === "/login") continue;
      await page.goto(url);
      await expect(content(page, url, text)).toBeVisible();
      expect.soft(await page.evaluate(underControl), name).toEqual([]);
    }
  });
}
