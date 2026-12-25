import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider, createMemoryHistory } from "@tanstack/react-router";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "../api/client";
import { createApp } from "../router";
import type { DocumentDetail } from "../types/api";

const api = vi.hoisted(() => ({ apiFetch: vi.fn(), getSession: vi.fn() }));
vi.mock("../api/client", async (orig) => ({ ...(await orig<typeof import("../api/client")>()), apiFetch: api.apiFetch }));
vi.mock("../api/session", () => ({ getSession: api.getSession, login: vi.fn(), logout: vi.fn() }));

const TEXT = "Hoy fue un dia tranquilo.\n<b>not markup</b> & more";
const doc = (over: Partial<DocumentDetail> = {}): DocumentDetail => ({
  handle: "d:x4b8tq", date: "2026-03-14", kind: "journal", lang: "es", author: "user", client: "cli", text: TEXT,
  nodes: [{ handle: "n:abc123", name: "Alder", node_type: "Person" }], original: null, occurred_at: "2026-03-14", saved_at: new Date(2026, 6, 5, 12).getTime(), ...over,
});

function mount(path = "/docs/x4b8tq") {
  const app = createApp(createMemoryHistory({ initialEntries: [path] }));
  render(<QueryClientProvider client={app.queryClient}><RouterProvider router={app.router} /></QueryClientProvider>);
  return app;
}

beforeEach(() => {
  vi.resetAllMocks();
  api.getSession.mockResolvedValue({ expires_in_secs: 100 });
  api.apiFetch.mockResolvedValue(doc());
});

const main = () => within(screen.getByRole("main"));

describe("DocumentView", () => {
  it("loading", async () => {
    api.apiFetch.mockReturnValue(new Promise(() => {}));
    mount();
    expect(await screen.findByRole("status", { name: "Loading document" })).toBeInTheDocument();
  });

  it.each([
    ["2026-03-14", "2026-03-14 · Journal"],
    ["2026-03", "2026-03 · Journal"],
    [null, "Journal · no date recorded"],
  ])("heads a document dated %s, and always says when it was saved", async (occurred_at, heading) => {
    api.apiFetch.mockResolvedValue(doc({ occurred_at, date: "2026-07-05" }));
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: heading })).toBeInTheDocument();
    expect(main().getByText("Saved 2026-07-05")).toBeInTheDocument();
  });

  it("404 shows not-found copy without Retry", async () => {
    api.apiFetch.mockRejectedValue(new ApiError(404, null));
    mount();
    expect(await screen.findByText("This document was not found.", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(main().getByRole("link", { name: "Index" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("410 shows the tombstone, not an ErrorState", async () => {
    api.apiFetch.mockRejectedValue(new ApiError(410, { error: "forgotten" }));
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: "Forgotten" }, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.getByText("This document was forgotten. Its content has been erased.")).toBeInTheDocument();
    expect(screen.getByText("d:x4b8tq")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(main().getByRole("link", { name: "Index" })).toBeInTheDocument();
  });

  it("409 offers the Index", async () => {
    api.apiFetch.mockRejectedValue(new ApiError(409, { error: "ambiguous" }));
    mount();
    await screen.findByText(/matches more than one/, {}, { timeout: 3000 });
    expect(main().getByRole("link", { name: "Index" })).toBeInTheDocument();
  });

  it("500 shows ErrorState and Retry refetches", async () => {
    api.apiFetch.mockRejectedValue(new ApiError(500, null));
    mount();
    expect(await screen.findByText("Could not load this document.", {}, { timeout: 4000 })).toBeInTheDocument();
    api.apiFetch.mockResolvedValue(doc());
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("heading", { level: 1, name: "2026-03-14 · Journal" })).toBeInTheDocument();
  });

  it("full: header, meta, entities, verbatim reader with lang", async () => {
    mount();
    expect(await screen.findByRole("heading", { level: 1, name: "2026-03-14 · Journal" })).toBeInTheDocument();
    expect(screen.queryByText(/Written by You/)).toBeNull();
    expect(screen.getByText("Saved from cli")).toBeInTheDocument();
    expect(main().getByRole("link", { name: "Alder" })).toHaveAttribute("href", "/nodes/abc123");
    const article = screen.getByRole("article");
    expect(article.textContent).toBe(TEXT);
    expect(article).toHaveAttribute("lang", "es");
    expect(article).toHaveClass("reader");
    expect(article.querySelector("b")).toBeNull();
    expect(main().queryByRole("link", { name: "Index" })).toBeNull();
    expect(screen.queryByRole("navigation", { name: "Document versions" })).toBeNull();
  });

  it("und language sets no lang attribute", async () => {
    api.apiFetch.mockResolvedValue(doc({ lang: "und" }));
    mount();
    expect(await screen.findByRole("article")).not.toHaveAttribute("lang");
  });

  it("empty entities copy", async () => {
    api.apiFetch.mockResolvedValue(doc({ nodes: [] }));
    mount();
    expect(await screen.findByText("No entities are linked to this document.")).toBeInTheDocument();
  });

  it("original: switch marks as written, click shows the original and replaces history", async () => {
    api.apiFetch.mockResolvedValue(doc({ original: { lang: "en", text: "Today was a quiet day." } }));
    const app = mount();
    const written = await screen.findByRole("link", { name: "Spanish · as written" });
    expect(written).toHaveAttribute("aria-current", "page");
    const current = () => within(screen.getByRole("navigation", { name: "Document versions" })).getAllByRole("link").filter((l) => l.hasAttribute("aria-current"));
    expect(current()).toHaveLength(1);
    await userEvent.click(screen.getByRole("link", { name: "English" }));
    expect(await screen.findByText("Today was a quiet day.")).toBeInTheDocument();
    expect(app.router.state.location.href).toBe("/docs/x4b8tq?view=alternate");
    expect(screen.getByRole("article")).toHaveAttribute("lang", "en");
    expect(screen.getByRole("link", { name: "English" })).toHaveAttribute("aria-current", "page");
    expect(current()).toHaveLength(1);
    expect(app.router.history.length).toBe(1);
  });

  it("deep link ?view=alternate opens the original; without an original shows the canonical text", async () => {
    api.apiFetch.mockResolvedValue(doc({ original: { lang: "es", text: "Otra version." } }));
    mount("/docs/x4b8tq?view=alternate");
    expect(await screen.findByText("Otra version.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Spanish · other version" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Spanish · as written" })).not.toHaveAttribute("aria-current");
  });

  it("alternate without an original shows the canonical text", async () => {
    mount("/docs/x4b8tq?view=alternate");
    expect((await screen.findByRole("article")).textContent).toBe(TEXT);
  });

  const OTHER = "Another stored version, not the text as written";
  const above = () => screen.getByRole("article").previousElementSibling;

  it.each([
    ["user", "", "In my words"],
    ["agent", "", "Written by an agent"],
    ["user", "?view=alternate", OTHER],
    ["agent", "?view=alternate", OTHER],
  ] as const)("attributes %s text%s directly above it", async (author, search, line) => {
    api.apiFetch.mockResolvedValue(doc({ author, original: { lang: "en", text: "Stored version." } }));
    mount(`/docs/x4b8tq${search}`);
    await screen.findByRole("article");
    expect(above()).toHaveTextContent(line);
    expect(screen.queryByText("In my words") !== null).toBe(line === "In my words");
  });

  it.each([["user", "In my words"], ["agent", "Written by an agent"]] as const)(
    "alternate with no other version attributes %s text as written",
    async (author, line) => {
      api.apiFetch.mockResolvedValue(doc({ author }));
      mount("/docs/x4b8tq?view=alternate");
      await screen.findByRole("article");
      expect(above()).toHaveTextContent(line);
    },
  );

  it("In my words returns after switching back", async () => {
    api.apiFetch.mockResolvedValue(doc({ original: { lang: "en", text: "Stored version." } }));
    mount();
    await userEvent.click(await screen.findByRole("link", { name: "English" }));
    await screen.findByText("Stored version.");
    expect(screen.queryByText("In my words")).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Spanish · as written" }));
    expect(await screen.findByText("In my words")).toBeInTheDocument();
  });

  it("shows a very long text whole and verbatim", async () => {
    const text = "Invented line <i>not markup</i> & more.\n\n".repeat(5000).padEnd(200_000, "x");
    api.apiFetch.mockResolvedValue(doc({ text }));
    mount();
    const article = await screen.findByRole("article");
    expect(article.textContent).toBe(text);
    expect(article.querySelector("i")).toBeNull();
  });
});
