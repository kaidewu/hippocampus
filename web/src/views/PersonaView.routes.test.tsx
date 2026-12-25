import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, UnauthorizedError } from "../api/client";
import { formatWhen } from "../lib/format";
import { createApp } from "../router";
import type { LibraryNode, ListPage, LivingPersona, LivingSection, PersonaSection } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const SECTIONS: [PersonaSection, string][] = [
  ["profile", "Profile"], ["identity", "Identity"], ["ideology_values", "Values"],
  ["tastes_likes", "Preferences"], ["dislikes_boundaries", "Boundaries"], ["communication_patterns", "Communication patterns"],
];
const at = (i: number) => new Date(2026, 2, 10 + i, 9, 30).getTime();
const full = (): LivingSection[] =>
  SECTIONS.map(([section], i) => ({ section, content: `Invented text ${i}. Ask about Quillfen.`, updated_by: `atlas-${i}`, updated_at: at(i) }));
const blank = (): LivingSection[] =>
  SECTIONS.map(([section]) => ({ section, content: null, updated_by: null, updated_at: null }));

const nodes = (items: LibraryNode[], next: string | null = null, total = items.length): ListPage<LibraryNode> =>
  ({ items, total, next, prev: null });
const goal: LibraryNode = { handle: "n:goal1", name: "Quillfen", node_type: "Goal", summary: "An invented goal." };
const term: LibraryNode = { handle: "n:term1", name: "Vessaday", node_type: "Term", summary: null };

let persona: () => Promise<LivingPersona>;
let goals: () => Promise<ListPage<LibraryNode>>;
let terms: () => Promise<ListPage<LibraryNode>>;
const calls = () => api.apiFetch.mock.calls.map(([p]) => String(p));
const fail = () => Promise.reject(new ApiError(500, null));

function mount(path = "/persona") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

const region = (name: string) => screen.findByRole("region", { name }, { timeout: 3000 });
const link = (name: string) => screen.findByRole("link", { name }, { timeout: 3000 });

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  persona = async () => ({ sections: full() });
  goals = async () => nodes([goal]);
  terms = async () => nodes([term]);
  api.apiFetch.mockImplementation(async (path: string) => {
    if (path === "/api/persona") return persona();
    if (path === "/api/library/nodes?type=Goal") return goals();
    if (path === "/api/library/nodes?type=Term") return terms();
    throw new ApiError(404, null);
  });
});

describe("living persona route", () => {
  it("loads nothing until it is opened from More", async () => {
    mount("/");
    const nav = await screen.findByRole("navigation", { name: "Explore" });
    expect(calls()).toEqual([]);
    await userEvent.click(within(nav).getByRole("button", { name: "More" }));
    expect(calls()).toEqual([]);
    await userEvent.click(within(nav).getByRole("link", { name: "Living Persona", hidden: true }));
    await link("Vessaday");
    await region("Identity");
    expect(calls().sort()).toEqual(["/api/library/nodes?type=Goal", "/api/library/nodes?type=Term", "/api/persona"]);
    expect(api.apiFetch.mock.calls.every(([, init]) => !init)).toBe(true);
  });

  it("shows each updater and time inside its own section", async () => {
    mount();
    await region("Identity");
    for (const [i, [, label]] of SECTIONS.entries()) {
      const own = await region(label);
      expect(own).toHaveTextContent(`Invented text ${i}.`);
      expect(own).toHaveTextContent(`Last updated by atlas-${i}, ${formatWhen(at(i))}`);
      expect(own.querySelector("time")).toHaveAttribute("dateTime", new Date(at(i)).toISOString());
    }
    const agents = await region("Context kept by agents");
    expect(within(agents).getAllByRole("heading", { level: 3 })).toHaveLength(5);
    expect(agents).not.toHaveTextContent("atlas-0");
  });

  it("says what is unknown or missing", async () => {
    persona = async () => {
      const sections = blank();
      sections[1] = { ...sections[1]!, content: "Invented one.", updated_by: "atlas" };
      sections[2] = { ...sections[2]!, content: "Invented two.", updated_at: at(2) };
      sections[3] = { ...sections[3]!, content: "Invented three." };
      sections[4] = { ...sections[4]!, updated_by: "atlas", updated_at: at(4) };
      return { sections };
    };
    mount();
    expect(await region("Identity")).toHaveTextContent("Last updated by atlas. Date unknown.");
    expect(await region("Values")).toHaveTextContent(`Last updated ${formatWhen(at(2))}. Updater unknown.`);
    expect(await region("Preferences")).toHaveTextContent("Updater and date unknown.");
    const bounds = await region("Boundaries");
    expect(bounds).toHaveTextContent("Nothing recorded yet.");
    expect(bounds).toHaveTextContent(`Last updated by atlas, ${formatWhen(at(4))}`);
    expect(screen.getByRole("main")).not.toHaveTextContent("—");
  });

  it("shows the empty message and still shows goals and terms", async () => {
    persona = async () => ({ sections: blank() });
    mount();
    expect(await screen.findByText("No persona recorded yet. Agents add to it as they learn about you.")).toBeInTheDocument();
    expect(await link("Quillfen")).toBeInTheDocument();
    expect(await link("Vessaday")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Identity" })).toBeNull();
  });

  it("links recorded goals and terms, never names inside persona text", async () => {
    mount();
    const identity = await region("Identity");
    expect(identity).toHaveTextContent("Quillfen");
    expect(within(identity).queryByRole("link")).toBeNull();
    expect(await link("Quillfen")).toHaveAttribute("href", "/nodes/goal1");
    expect(await link("Vessaday")).toHaveAttribute("href", "/nodes/term1");
    expect(await region("Recorded goals")).toHaveTextContent("An invented goal.");
    expect(screen.queryByText(/^Showing/)).toBeNull();
    expect(screen.queryByRole("link", { name: /in the Index/ })).toBeNull();
  });

  it("counts a partial list and points to the Index", async () => {
    goals = async () => nodes([goal], "c2", 63);
    terms = async () => nodes([term], "c2", 70);
    mount();
    expect(await link("All goals in the Index")).toHaveAttribute("href", "/library?type=Goal");
    expect(await link("All terms in the Index")).toHaveAttribute("href", "/library?type=Term");
    expect(await region("Recorded goals")).toHaveTextContent("Showing 1 of 63.");
  });

  it("says when there are no goals or terms", async () => {
    goals = async () => nodes([]);
    terms = goals;
    mount();
    expect(await screen.findByText("No goals recorded yet.")).toBeInTheDocument();
    expect(await screen.findByText("No terms recorded yet.")).toBeInTheDocument();
  });

  it("shows loading", async () => {
    persona = () => new Promise(() => {});
    mount();
    expect(await screen.findByRole("status", { name: "Loading your persona" })).toBeInTheDocument();
    expect(await link("Quillfen")).toBeInTheDocument();
  });

  it("retries a failed persona read while goals stay", async () => {
    persona = fail;
    mount();
    const alert = await screen.findByRole("alert", undefined, { timeout: 5000 });
    expect(alert).toHaveTextContent("Could not load your persona.");
    expect(await link("Quillfen")).toBeInTheDocument();
    persona = async () => ({ sections: full() });
    await userEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await region("Identity")).toBeInTheDocument();
  });

  it("keeps the persona when terms fail", async () => {
    terms = fail;
    mount();
    expect(await screen.findByRole("alert", undefined, { timeout: 5000 })).toHaveTextContent("Could not load terms.");
    expect(await region("Identity")).toBeInTheDocument();
    expect(await link("Quillfen")).toBeInTheDocument();
  });

  it("goes to login when the session is gone", async () => {
    persona = () => {
      api.getSession.mockRejectedValue(new UnauthorizedError(null));
      return Promise.reject(new UnauthorizedError(null));
    };
    const { router } = mount();
    await waitFor(() => expect(router.state.location.href).toBe("/login?next=%2Fpersona"));
  });

  it("offers no editing", async () => {
    mount();
    await region("Identity");
    await link("Vessaday");
    await link("Quillfen");
    const main = within(screen.getByRole("main"));
    for (const role of ["form", "textbox", "button"]) expect(main.queryByRole(role)).toBeNull();
    expect(screen.getByRole("main").querySelector("form, input, textarea, button, [contenteditable]")).toBeNull();
  });
});
