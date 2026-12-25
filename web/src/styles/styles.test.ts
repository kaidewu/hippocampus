import { readFileSync } from "node:fs";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { contrastRatio } from "../lib/contrast";

const css = readFileSync("src/styles/tokens.css", "utf8");

const PALETTES = ["synapse", "grove", "echo", "tide", "graphite"] as const;
const PRIMITIVES = [
  "--color-paper", "--color-paper-2", "--color-ink", "--color-ink-2", "--color-accent",
  "--color-accent-2", "--color-rule", "--color-line", "--color-voice", "--color-note",
] as const;
type Scheme = "light" | "dark";
type Values = Record<(typeof PRIMITIVES)[number], string>;

const v = (...x: string[]): Values => Object.fromEntries(PRIMITIVES.map((n, i) => [n, x[i]])) as Values;
const TABLE: Record<(typeof PALETTES)[number], Record<Scheme, Values>> = {
  synapse: {
    light: v("#F7F9FF", "#E9EFFE", "#171D3B", "#465270", "#7337AD", "#204FC0", "#C4CEE8", "#717FA4", "#972E58", "#F8ECF3"),
    dark: v("#0E1120", "#181E34", "#E9EDFF", "#ADB9DB", "#C9A3FF", "#92BAFF", "#384465", "#788BB5", "#FFA6C5", "#281C2E"),
  },
  grove: {
    light: v("#F5F8F2", "#E5EFE0", "#17291E", "#435C4A", "#585F0B", "#17613B", "#C1D0BC", "#687F6C", "#81375F", "#F4EDF1"),
    dark: v("#0E1511", "#19251D", "#E4F1E6", "#ADC5B3", "#D5DF71", "#86D8A4", "#384D3E", "#779881", "#EFA9D1", "#291D27"),
  },
  echo: {
    light: v("#FCF6FB", "#F1E7F4", "#321C34", "#674E68", "#324FA0", "#743082", "#DDC6DE", "#907194", "#9B2544", "#FBE8EC"),
    dark: v("#19111B", "#291D30", "#F5E7F5", "#C7B0CD", "#A6BBFF", "#DFA9F4", "#523956", "#AA87B0", "#FF9FB3", "#351C29"),
  },
  tide: {
    light: v("#F2F9FC", "#E0EFF6", "#102B3D", "#405D70", "#3247A0", "#006180", "#B6D2DF", "#5E8092", "#66429B", "#EDEEFA"),
    dark: v("#09161F", "#102736", "#E2F3FC", "#AEC9DA", "#A1B6FF", "#67D9FC", "#305063", "#729FB7", "#D0B5FF", "#222541"),
  },
  graphite: {
    light: v("#F8F8F7", "#EBEBEA", "#1D1E20", "#51545A", "#A02235", "#353B46", "#CCCDCE", "#76797F", "#694851", "#F1EBED"),
    dark: v("#131415", "#212325", "#EEEFEF", "#B9BCC2", "#FF909F", "#C9D2DF", "#42454A", "#8C9199", "#DFB8C2", "#2C2326"),
  },
};
const ERROR: Record<Scheme, string> = { light: "#9B2C2C", dark: "#F2897C" };

const mix = (a: string, b: string, share: number) =>
  `#${[1, 3, 5].map((i) => Math.round(parseInt(a.slice(i, i + 2), 16) * share + parseInt(b.slice(i, i + 2), 16) * (1 - share)).toString(16).padStart(2, "0")).join("")}`;

const root = document.documentElement;
function select(palette: string | null, scheme: Scheme | null) {
  for (const [attr, val] of [["data-palette", palette], ["data-scheme", scheme]] as const) {
    if (val) root.setAttribute(attr, val);
    else root.removeAttribute(attr);
  }
}
const prop = (name: string, el: Element = root) => getComputedStyle(el).getPropertyValue(name).trim();
const hex = (s: string) => s.toUpperCase();

const shared: Record<string, string> = {
  "--glass-blur": "blur(18px) saturate(140%)",
  "--text-read": "1.125rem", "--leading-read": "1.7", "--measure-read": "62ch",
  "--radius-sm": "6px", "--radius-md": "10px", "--radius-lg": "14px",
};

beforeAll(() => {
  const style = document.createElement("style");
  style.textContent = css;
  document.head.append(style);
});
afterEach(() => select(null, null));

const combos = PALETTES.flatMap((p) => (["light", "dark"] as const).map((s) => [p, s] as const));

describe("tokens", () => {
  it.each(combos)("%s %s resolves the primitive and derived values", (p, s) => {
    select(p, s);
    const t = TABLE[p][s];
    for (const n of PRIMITIVES) expect(hex(prop(n)), n).toBe(t[n]);
    expect(hex(prop("--color-paper-3"))).toBe(t["--color-paper"]);
    expect(hex(prop("--color-muted"))).toBe(t["--color-ink-2"]);
    expect(hex(prop("--color-focus"))).toBe(t["--color-accent-2"]);
    expect(hex(prop("--graph-edge"))).toBe(t["--color-line"]);
    expect(prop("--graph-link")).toMatch(/^color-mix\(in srgb, .+ 50%, .+\)$/);
    expect(hex(prop("--color-accent-ink"))).toBe(s === "light" ? "#FFFFFF" : t["--color-paper"]);
    expect(hex(prop("--color-error"))).toBe(ERROR[s]);
  });

  it("root with no attributes is Synapse light", () => {
    for (const n of PRIMITIVES) expect(hex(prop(n))).toBe(TABLE.synapse.light[n]);
  });

  it("a palette element under a dark root resolves that palette in dark", () => {
    select("grove", "dark");
    const span = document.createElement("span");
    span.dataset.palette = "tide";
    document.body.append(span);
    expect(hex(prop("--color-accent-2", span))).toBe(TABLE.tide.dark["--color-accent-2"]);
    expect(hex(prop("--color-paper"))).toBe(TABLE.grove.dark["--color-paper"]);
    span.remove();
  });

  it("every palette block declares exactly the primitives", () => {
    const blocks = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((m) => /data-palette/.test(m[1] ?? ""));
    expect(blocks).toHaveLength(PALETTES.length * 2);
    for (const m of blocks) {
      const names = [...(m[2] ?? "").matchAll(/(--[\w-]+):/g)].map((x) => x[1]);
      expect(names).toEqual([...PRIMITIVES]);
    }
  });

  it.each(Object.entries(shared))("%s is declared once", (name, value) => {
    expect(prop(name)).toBe(value);
  });

  it.each([
    "var(--color-accent)", "var(--color-accent-2)", "var(--color-voice)", "var(--color-ink-2)",
    "color-mix(in srgb, var(--color-accent) 66%, var(--color-paper))", "color-mix(in srgb, var(--color-accent-2) 66%, var(--color-paper))",
  ].map((value, i) => [i + 1, value] as const))("family %i follows the palette: %s", (i, value) => {
    expect([...css.matchAll(new RegExp(`--node-${i}:\\s*([^;]+);`, "g"))].map((m) => m[1])).toEqual([value]);
  });

  it("fonts use self-hosted variable faces", () => {
    expect(prop("--font-body")).toContain('"Plus Jakarta Sans Variable"');
    expect(prop("--font-read")).toContain('"Newsreader Variable"');
    expect(prop("--font-display")).toBe(prop("--font-read"));
  });

  it("color-scheme follows the resolved scheme", () => {
    expect(prop("color-scheme")).toBe("light dark");
    select("synapse", "dark");
    expect(prop("color-scheme")).toBe("dark");
    select("synapse", "light");
    expect(prop("color-scheme")).toBe("light");
  });
});

describe("contrast", () => {
  const texts = ["--color-ink", "--color-ink-2", "--color-accent", "--color-accent-2"] as const;
  const ratio = (a: string, b: string) => contrastRatio(a, b);
  describe.each(combos)("%s %s", (p, s) => {
    const t = TABLE[p][s];
    const papers = [t["--color-paper"], t["--color-paper-2"]];
    const accentInk = s === "light" ? "#FFFFFF" : t["--color-paper"];
    it("family colors on paper >= 3", () => {
      const paper = t["--color-paper"];
      const families = [
        t["--color-accent"], t["--color-accent-2"], t["--color-voice"], t["--color-ink-2"],
        mix(t["--color-accent"], paper, 0.66), mix(t["--color-accent-2"], paper, 0.66),
      ];
      families.forEach((color, i) => expect(ratio(color, paper), `--node-${i + 1}`).toBeGreaterThanOrEqual(3));
    });
    it("text tokens on paper and paper-2 >= 4.5", () => {
      for (const n of texts) for (const bg of papers) expect(ratio(t[n], bg), n).toBeGreaterThanOrEqual(4.5);
      for (const bg of papers) expect(ratio(ERROR[s], bg)).toBeGreaterThanOrEqual(4.5);
    });
    it("voice on paper, paper-2 and note >= 4.5", () => {
      for (const bg of [...papers, t["--color-note"]]) expect(ratio(t["--color-voice"], bg)).toBeGreaterThanOrEqual(4.5);
    });
    it("ink on note >= 4.5", () => {
      expect(ratio(t["--color-ink"], t["--color-note"])).toBeGreaterThanOrEqual(4.5);
    });
    it("links and meta on note >= 4.5", () => {
      for (const n of ["--color-ink-2", "--color-accent", "--color-accent-2"] as const) {
        expect(ratio(t[n], t["--color-note"]), n).toBeGreaterThanOrEqual(4.5);
      }
    });
    it("accent-ink on accent and paper on accent-2 >= 4.5", () => {
      expect(ratio(accentInk, t["--color-accent"])).toBeGreaterThanOrEqual(4.5);
      expect(ratio(t["--color-paper"], t["--color-accent-2"])).toBeGreaterThanOrEqual(4.5);
    });
    it("line and focus on paper and paper-2 >= 3, ink-2 ring on paper >= 3", () => {
      for (const bg of papers) {
        expect(ratio(t["--color-line"], bg)).toBeGreaterThanOrEqual(3);
        expect(ratio(t["--color-accent-2"], bg)).toBeGreaterThanOrEqual(3);
      }
      expect(ratio(t["--color-ink-2"], t["--color-paper"])).toBeGreaterThanOrEqual(3);
    });
  });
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

  it("transcript grids cannot be widened by their content and the owner sits on the note surface", () => {
    const app = readFileSync("src/styles/app.css", "utf8");
    for (const sel of ["transcript", "turn"]) {
      expect(new RegExp(`^\\.${sel} \\{([^}]*)\\}`, "m").exec(app)?.[1]).toContain("grid-template-columns: minmax(0, 1fr)");
    }
    expect(/^\.turn-user \{([^}]*)\}/m.exec(app)?.[1]).toContain("background: var(--color-note)");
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

describe("page heading and attribution styles", () => {
  const all = rules(readFileSync("src/styles/app.css", "utf8"));
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("sizes the focus ring to the heading, inside the page", () => {
    for (const d of ["justify-self: start", "max-inline-size: 100%", "outline-offset: var(--space-2xs)"])
      expect(body(".page > h1")).toContain(d);
  });

  it("marks only the owner's line in voice", () => {
    expect(body(".attribution")).toContain("var(--color-ink-2)");
    expect(body(".attribution-user")).toContain("var(--color-voice)");
  });
});

describe("agent lens styles", () => {
  const all = rules(readFileSync("src/styles/app.css", "utf8"));
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("is a flat note between hairlines with a capped measure", () => {
    expect(body(".agent-lens")).toContain("border-block: var(--rule-hair) solid var(--color-line)");
    expect(body(".agent-lens")).toContain("color: var(--color-ink-2)");
    expect(body(".agent-lens")).not.toMatch(/glass|shadow|gradient|transition|animation|background|radius|#[0-9a-f]{3,8}\b/i);
    expect(body(".agent-lens h2")).toContain("font-size: var(--text-md)");
    expect(body(".agent-lens p")).toContain("max-inline-size: 70ch");
  });
});

describe("article styles", () => {
  const article = readFileSync("src/styles/article.css", "utf8");
  const all = rules(article);
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("line 1 is the Hallmark stamp", () => {
    expect(article.split("\n")[0]).toMatch(/^\/\* Hallmark · shape: app screen/);
  });

  it("title wraps long names with a fluid size and no hyphenation", () => {
    const h1 = body(".article-entry h1");
    expect(h1).toContain("overflow-wrap: anywhere");
    expect(h1).toContain("clamp(");
    expect(article).not.toContain("hyphens");
  });

  it("summary uses the reading font", () => {
    expect(body(".article-summary")).toContain("var(--font-read)");
  });

  it("links use accent-2 and stay underlined", () => {
    const a = body(".article a");
    expect(a).toContain("var(--color-accent-2)");
    expect(a).toContain("text-decoration-line: underline");
  });

  it("stamp names the local map", () => {
    expect(article.split("\n").slice(0, 4).join("\n")).toContain("local map");
  });

  it("stamp names the trail and the link preview", () => {
    const stamp = article.split("\n").slice(0, 4).join("\n");
    expect(stamp).toContain("memory trail");
    expect(stamp).toContain("link preview");
  });

  it("the trail spans both columns and its links are tall enough", () => {
    expect(body(".memory-trail")).toContain("grid-column: 1 / -1");
    expect(body(".memory-trail a")).toContain("min-block-size: 2.25rem");
  });

  it("the preview is a fixed note that keeps the pointer and the closed-popover rule", () => {
    const b = body(".link-preview");
    expect(b).toContain("position: fixed");
    expect(b).toContain("inset: auto");
    expect(b).toContain("margin: 0");
    expect(b).not.toMatch(/pointer-events|box-shadow|display:/);
  });

  it("expanded map is a fixed overlay that contains overscroll", () => {
    const b = body(".local-map[data-expanded]");
    expect(b).toContain("position: fixed");
    expect(b).toContain("overscroll-behavior: contain");
  });

  it("expanded map keeps a usable stage floor and frees the list in short viewports", () => {
    expect(body(".local-map[data-expanded] .graph-stage")).toContain("min-block-size: min(20rem, 60dvh)");
    expect(body(".local-map[data-expanded]")).toContain("minmax(min(20rem, 60dvh), 1fr)");
    expect(article).toMatch(/@media \(max-height: 40rem\) \{\s*\.local-map-list \{ max-block-size: none; \}/);
  });

  it("inline map hands one-finger vertical scroll to the page", () => {
    expect(body(".local-map:not([data-expanded]) .graph-canvas canvas")).toContain("touch-action: pan-y !important");
  });

  it("has no table rules and tells the two source sections apart", () => {
    expect(article).not.toMatch(/\.article \.data-table|container-type|@container/);
    expect(body(".sources-user .source-list")).toContain("background: var(--color-note)");
    expect(body(".sources-user h2")).toContain("var(--color-voice)");
    expect(body(".sources-user blockquote")).toContain("var(--font-read)");
    expect(body(".source-list blockquote")).toContain("var(--font-body)");
    expect(article.slice(0, article.indexOf(".timeline-page"))).not.toMatch(/border-(left|inline-start)|box-shadow/);
  });

  it("uses tokens only, no raw hex", () => {
    expect(article.replace(/\/\*[\s\S]*?\*\//g, "")).not.toMatch(/#[0-9a-f]{3,8}\b/i);
  });
});

describe("graph canvas styles", () => {
  const all = rules(readFileSync("src/styles/app.css", "utf8"));
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("toolbar buttons are 44px, flat paper and not glass", () => {
    const button = body(".graph-tools button");
    expect(button).toContain("min-block-size: 2.75rem");
    expect(button).toContain("min-inline-size: 2.75rem");
    expect(button).toContain("var(--color-paper)");
    expect(button).not.toContain("glass");
  });

  it("the focusable canvas group has a focus ring", () => {
    expect(body(".graph-canvas:focus-visible")).toMatch(/outline: [^;]*var\(--color-focus\)/);
  });

  it("forced colors keep toolbar borders visible", () => {
    const app = readFileSync("src/styles/app.css", "utf8");
    expect(app).toMatch(/forced-colors: active\)\s*\{\s*\.graph-tools button\s*\{\s*border-color: ButtonText/);
  });
});

describe("type swatches", () => {
  const app = readFileSync("src/styles/app.css", "utf8");

  it("is a circle for every family", () => {
    expect(/^\.type-swatch \{([^}]*)\}/m.exec(app)?.[1]).toContain("border-radius: 50%");
    expect(rules(app).filter((r) => r.selector.includes(".family-") && r.body.includes("clip-path"))).toEqual([]);
  });

  it("keeps the swatch in CanvasText under forced colors, after the family hues", () => {
    const forced = app.indexOf(".type-swatch { background: CanvasText; forced-color-adjust: none; }");
    expect(forced).toBeGreaterThan(app.indexOf(".family-6 { background"));
  });
});

describe("graph page styles", () => {
  const app = readFileSync("src/styles/app.css", "utf8");
  const all = rules(app);
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("puts the filters in a side column from 64rem, without glass or motion", () => {
    expect(app).toMatch(/@media \(min-width: 64rem\) \{\s*\.graph-frame \{ grid-template-columns: 14rem minmax\(0, 1fr\); \}/);
    expect(body(".graph-filters")).not.toMatch(/glass|shadow|gradient|transition/);
  });

  it("shortens only the page's stage on narrow screens", () => {
    expect(app).toContain("@media (max-width: 40rem) { .graph-page .graph-stage { block-size: min(28rem, 63dvh); } }");
    expect(app).toContain(".graph-page .graph-stage { block-size: max(28rem, 60dvh); }");
  });

  it("keeps the disclosure summary 44px high", () => {
    expect(body(".graph-filters summary")).toContain("min-height: 44px");
  });
});

describe("suggestion list styles", () => {
  const wiki = readFileSync("src/styles/wiki.css", "utf8");
  const all = rules(wiki);
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("drops below the field, flat and bounded, without moving it", () => {
    const list = body(".wiki-suggestions");
    for (const d of ["position: absolute", "z-index: var(--z-dropdown)", "max-height: min(24rem, var(--suggestions-room, 50dvh))", "overflow-y: auto", "overscroll-behavior: contain", "var(--color-line)", "var(--radius-sm)"])
      expect(list).toContain(d);
    expect(list).not.toMatch(/glass|shadow|gradient|transition|animation|#[0-9a-f]{3,8}\b/i);
  });

  it("keeps rows 44px, wraps names and marks the active row beyond hue", () => {
    expect(body(".wiki-suggestions li")).toContain("min-height: 2.75rem");
    expect(body(".wiki-suggestion-name")).toContain("overflow-wrap: anywhere");
    expect(body(".wiki-suggestion-name")).not.toContain("ellipsis");
    expect(body('.wiki-suggestions li[aria-selected="true"]')).toContain("outline: 2px solid var(--color-focus)");
    expect(wiki).toContain("outline-color: Highlight");
    expect(wiki).toMatch(/@media \(hover: hover\) \{ \.wiki-suggestions li:hover/);
  });
});

describe("settings styles", () => {
  const all = rules(readFileSync("src/styles/app.css", "utf8"));
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it.each([".settings-section", ".password-form"])("%s cannot be widened by its content", (sel) => {
    expect(body(sel)).toContain("grid-template-columns: minmax(0, 1fr)");
  });

  it.each([".settings-section", ".confirm-dialog"])("%s wraps long device names", (sel) => {
    expect(body(sel)).toContain("overflow-wrap: anywhere");
  });

  it("keeps the table button on one line", () => {
    expect(body(".settings-section td button")).toContain("white-space: nowrap");
  });
});

describe("living persona styles", () => {
  const all = rules(readFileSync("src/styles/article.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, ""));
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("keeps line breaks, wraps long words and caps the measure", () => {
    expect(body(".persona-page .persona-text")).toContain("white-space: pre-wrap");
    for (const d of ["overflow-wrap: anywhere", "max-width: var(--measure-read)"]) expect(body(".persona-page p")).toContain(d);
    expect(body(".persona-list li")).toContain("overflow-wrap: anywhere");
  });

  it("sets the profile on the note surface in the owner's voice", () => {
    expect(body(".persona-profile")).toContain("background: var(--color-note)");
    expect(body(".persona-profile h2")).toContain("color: var(--color-voice)");
    expect(body(".persona-page .persona-profile .persona-text")).toContain("font-family: var(--font-read)");
    expect(body(".persona-page .persona-text")).toContain("font-family: var(--font-body)");
  });
});

describe("personal dictionary styles", () => {
  const css = readFileSync("src/styles/article.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const all = rules(css);
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("is a flat column with hairlines between entries", () => {
    expect(body(".dictionary-page")).toContain("var(--measure-read)");
    expect(body(".dictionary-list > li + li")).toContain("border-top: var(--rule-hair) solid var(--color-rule)");
    expect(body(".dictionary-list > li")).toContain("overflow-wrap: anywhere");
    const own = css.slice(css.indexOf(".dictionary-page"), css.indexOf(".timeline-page"));
    expect(own).not.toMatch(/shadow|border-left|border-inline-start|#[0-9a-f]{3,8}\b/i);
    expect(own.match(/background[^;]*/g)).toEqual(["background: var(--color-paper-2)"]);
    expect(body('.dictionary-list button[aria-expanded="true"]')).toContain("background: var(--color-paper-2)");
  });
});

describe("privacy screen styles", () => {
  const css = readFileSync("src/styles/wiki.css", "utf8");
  const own = css.slice(css.indexOf("/* Privacy Mode"));

  it("hides everything but the cover, at once and past any other rule", () => {
    expect(own).toContain("body > :not(.privacy-screen) * { visibility: hidden !important; transition: none !important; }");
  });

  it("covers the whole viewport in an opaque palette color, backdrop included", () => {
    expect(own).toContain("max-width: none; max-height: none; margin: 0;");
    expect(own).toContain("background: var(--color-paper);");
    expect(own).toContain(".privacy-screen::backdrop { background: var(--color-paper, Canvas); }");
    expect(own).not.toMatch(/#[0-9a-f]{3,8}\b|animation|opacity/i);
  });
});

describe("hide control styles", () => {
  const css = readFileSync("src/styles/wiki.css", "utf8");

  it("is a 44px control fixed in a lane that pages never lay out into", () => {
    expect(css).toMatch(/\.privacy-button \{[^}]*min-width: 2\.75rem; min-height: 2\.75rem;/);
    expect(css).toMatch(/\.wiki-prefs \.privacy-button \{ position: fixed; z-index: var\(--z-sticky\);[^}]*env\(safe-area-inset-top\)/);
    expect(css).toContain("[data-view] { padding-inline-end: max(0px, 2.75rem + env(safe-area-inset-right) - var(--gutter)); }");
  });
});

describe("memory timeline styles", () => {
  const css = readFileSync("src/styles/article.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const own = css.slice(css.indexOf(".timeline-page"));
  const all = rules(own);
  const body = (sel: string) => all.find((r) => r.selector === sel)?.body ?? "";

  it("is one flat column with a hairline rail, in palette tokens", () => {
    expect(body(".timeline-page")).toContain("var(--measure-read)");
    expect(body(".timeline-page")).toContain("overflow-wrap: anywhere");
    expect(own).toContain("border-inline-start: var(--rule-hair) solid var(--color-rule)");
    expect(own).not.toMatch(/shadow|background|border-radius|#[0-9a-f]{3,8}\b/i);
  });

  it("gives every link a 44px target", () => {
    expect(own).toMatch(/\.timeline-source\) \{[^}]*min-inline-size: 2\.75rem;\s*min-block-size: 2\.75rem;/);
  });
});
