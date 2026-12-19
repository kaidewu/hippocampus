import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { contrastRatio } from "../lib/contrast";

const css = readFileSync("src/styles/tokens.css", "utf8");
const darkStart = css.indexOf("@media (prefers-color-scheme: dark)");
const lightCss = css.slice(0, darkStart);
const darkCss = css.slice(darkStart, css.indexOf("\n.glass {"));

type Mode = "light" | "dark";
const blocks: Record<Mode, string> = { light: lightCss, dark: darkCss };

function token(mode: Mode, name: string): string {
  const m = new RegExp(`${name}:\\s*([^;]+);`).exec(blocks[mode]);
  if (!m?.[1]) throw new Error(`${name} missing in ${mode}`);
  return m[1].trim();
}

const modes: Record<string, [string, string]> = {
  "--color-paper": ["#F6F2EB", "#000000"],
  "--color-paper-2": ["#EFE9DF", "#0E1110"],
  "--color-paper-3": ["#FBF8F3", "#161A18"],
  "--glass-fill": ["#FBF8F3CC", "#161A18D1"],
  "--glass-edge": ["#D8CFC266", "#2A302D80"],
  "--glass-highlight": ["#FFFFFF99", "#FFFFFF1F"],
  "--color-ink": ["#221D18", "#EBF0EC"],
  "--color-ink-2": ["#5E5347", "#A3B0A9"],
  "--color-muted": ["#5E5347", "#A3B0A9"],
  "--color-accent": ["#A9431F", "#E06D44"],
  "--color-accent-ink": ["#FFFFFF", "#000000"],
  "--color-accent-2": ["#1C6F64", "#45B3A4"],
  "--color-focus": ["#1C6F64", "#45B3A4"],
  "--color-rule": ["#E0D7CA", "#1F2422"],
  "--graph-edge": ["#C9BFAF", "#2A302D"],
  "--color-error": ["#9B2C2C", "#F2897C"],
};

const shared: Record<string, string> = {
  "--glass-blur": "blur(18px) saturate(140%)",
  "--node-1": "#D96B43", "--node-2": "#3B9B8E", "--node-3": "#D49A2A",
  "--node-4": "#7A8F4E", "--node-5": "#C45A72", "--node-6": "#5285B5",
  "--text-read": "1.125rem", "--leading-read": "1.7", "--measure-read": "62ch",
  "--radius-sm": "6px", "--radius-md": "10px", "--radius-lg": "14px",
};

describe("tokens", () => {
  it.each(Object.entries(modes))("%s light and dark values", (name, [light, dark]) => {
    expect(token("light", name)).toBe(light);
    expect(token("dark", name)).toBe(dark);
  });

  it.each(Object.entries(shared))("%s is declared once", (name, value) => {
    expect(token("light", name)).toBe(value);
  });

  it("fonts use self-hosted variable faces", () => {
    expect(token("light", "--font-body")).toContain('"Plus Jakarta Sans Variable"');
    expect(token("light", "--font-read")).toContain('"Newsreader Variable"');
  });
});

describe("contrast", () => {
  const surfaces = ["--color-paper", "--color-paper-2", "--color-paper-3"];
  const texts = ["--color-ink", "--color-ink-2", "--color-accent", "--color-accent-2", "--color-error"];
  for (const mode of ["light", "dark"] as const) {
    it.each(texts.flatMap((t) => surfaces.map((s) => [t, s] as const)))(`${mode}: %s on %s >= 4.5`, (t, s) => {
      expect(contrastRatio(token(mode, t), token(mode, s))).toBeGreaterThanOrEqual(4.5);
    });
    it(`${mode}: accent-ink on accent >= 4.5`, () => {
      expect(contrastRatio(token(mode, "--color-accent-ink"), token(mode, "--color-accent"))).toBeGreaterThanOrEqual(4.5);
    });
    it(`${mode}: focus on paper >= 3`, () => {
      expect(contrastRatio(token(mode, "--color-focus"), token(mode, "--color-paper"))).toBeGreaterThanOrEqual(3);
    });
  }
});

function rules(source: string): { selector: string; body: string }[] {
  const out: { selector: string; body: string }[] = [];
  for (const m of source.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    out.push({ selector: (m[1] ?? "").trim(), body: m[2] ?? "" });
  }
  return out;
}

describe("rules", () => {
  const all = rules(css);

  it("backdrop-filter only inside .glass rules", () => {
    const offenders = all.filter((r) => /backdrop-filter/.test(r.body) && !/(^|\s)\.glass$/.test(r.selector));
    expect(offenders).toEqual([]);
    expect(all.some((r) => r.selector === ".glass" && /backdrop-filter/.test(r.body))).toBe(true);
  });

  it("no-support fallback is opaque", () => {
    const block = /@supports not[\s\S]*?\.glass\s*\{([^}]*)\}/.exec(css);
    expect(block?.[1]).toContain("background: var(--color-paper-3)");
  });

  it("reduced-transparency fallback is opaque and drops the blur", () => {
    const block = /@media \(prefers-reduced-transparency: reduce\)[\s\S]*?\.glass\s*\{([^}]*)\}/.exec(css);
    expect(block?.[1]).toContain("background: var(--color-paper-3)");
    expect(block?.[1]).toMatch(/(?<!-webkit-)backdrop-filter: none/);
  });

  it("focus ring uses the focus token and nothing removes outlines", () => {
    const base = readFileSync("src/styles/base.css", "utf8");
    expect(base).toMatch(/:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--color-focus\)/);
    expect(`${css}${base}`).not.toMatch(/outline:\s*(none|0)\b/);
  });

  it("line 1 is the Hallmark stamp", () => {
    expect(css.split("\n")[0]).toMatch(/^\/\* Hallmark · shape: app screen/);
  });

  it("transcript text uses the reading tokens", () => {
    const rule = /\.turn-text \{([^}]*)\}/.exec(readFileSync("src/styles/app.css", "utf8"))?.[1] ?? "";
    for (const t of ["--measure-read", "--text-read", "--leading-read"]) expect(rule).toContain(`var(${t})`);
  });
});

describe("reading pane styles", () => {
  const app = readFileSync("src/styles/app.css", "utf8");
  const rule = (sel: string) => new RegExp(`^${sel.replace(".", "\\.")}\\s*\\{([^}]*)\\}`, "m").exec(app)?.[1] ?? "";

  it.each([".reader", ".reader-short"])("%s uses the D4.3 reading tokens", (sel) => {
    const body = rule(sel);
    for (const t of ["--measure-read", "--font-read", "--text-read", "--leading-read"]) expect(body).toContain(`var(${t})`);
  });
});
