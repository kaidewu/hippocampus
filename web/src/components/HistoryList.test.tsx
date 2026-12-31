import { RouterProvider, createMemoryHistory, createRootRoute, createRoute, createRouter } from "@tanstack/react-router";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { HistoryEntry, HistoryEvent } from "../types/api";
import { HistoryList } from "./HistoryList";

const AT = new Date(2026, 2, 14, 9, 30).getTime();
const bea = { handle: "n:7kq2m9", name: "Bea", node_type: "Person" as const };
const entry = (event: HistoryEvent, over: Partial<HistoryEntry> = {}): HistoryEntry =>
  ({ at: AT, device: "cloud", merged: false, ...event, ...over }) as HistoryEntry;

async function mount(entries: HistoryEntry[]) {
  const root = createRootRoute({ component: () => <HistoryList entries={entries} /> });
  const nodes = createRoute({ getParentRoute: () => root, path: "/nodes/$key" });
  const docs = createRoute({ getParentRoute: () => root, path: "/docs/$key" });
  const index = createRoute({ getParentRoute: () => root, path: "/" });
  const router = createRouter({ routeTree: root.addChildren([nodes, docs, index]), history: createMemoryHistory({ initialEntries: ["/"] }) });
  await router.load();
  return render(<RouterProvider router={router} />);
}

const items = () => screen.getAllByRole("listitem").map((li) => li.textContent ?? "");

describe("HistoryList", () => {
  it("renders one sentence per event kind", async () => {
    await mount([
      entry({ kind: "created", name: "Alder", node_type: "Person", summary: null, created_at: new Date(2025, 2, 14).getTime() }),
      entry({ kind: "summary_set", summary: "Invented summary" }),
      entry({ kind: "alias_added", alias: "alder" }),
      entry({ kind: "merged" }),
      entry({ kind: "document_linked", document: { handle: "d:x4b8tq", date: "2026-03-14", kind: "journal" } }),
      entry({ kind: "link_created", dir: "out", edge_type: "friend_of", other: bea, note: null }),
      entry({ kind: "link_created", dir: "in", edge_type: "friend_of", other: bea, note: null }),
      entry({ kind: "link_created", dir: "out", edge_type: "friend_of", other: null, note: null }),
      entry({ kind: "link_note_set", note: "since school" }),
      entry({ kind: "original_set", field: "summary", lang: "es" }),
      entry({ kind: "attachment_added" }),
      entry({ kind: "closed" }),
      entry({ kind: "reopened" }),
    ]);
    const rows = items();
    expect(rows[0]).toContain("Created as Alder (Person), dated 2025-03-14");
    expect(rows[1]).toContain("Summary set");
    expect(rows[1]).toContain("Invented summary");
    expect(rows[2]).toContain("Alias added: alder");
    expect(rows[3]).toContain("Merged with a duplicate");
    expect(rows[4]).toContain("Linked to 2026-03-14 Journal");
    expect(rows[5]).toContain("Link added: friend of Bea");
    expect(rows[6]).toContain("Link added from Bea: friend of");
    expect(rows[7]).toContain("Link added to a forgotten entity");
    expect(rows[8]).toContain("Link note set: since school");
    expect(rows[9]).toContain("Original summary recorded (Spanish)");
    expect(rows[10]).toContain("Attachment added");
    expect(rows[11]).toContain("Closed");
    expect(rows[12]).toContain("Reopened");
    expect(document.querySelectorAll("time[datetime]")).toHaveLength(13);
    expect(screen.getByRole("link", { name: "2026-03-14 Journal" })).toHaveAttribute("href", "/docs/x4b8tq");
  });

  it("omits the dated suffix when the creation day matches", async () => {
    await mount([entry({ kind: "created", name: "Alder", node_type: "Person", summary: null, created_at: AT })]);
    expect(items()[0]).not.toContain("dated");
  });

  it("shows a forgotten document without a link", async () => {
    await mount([entry({ kind: "document_linked", document: null })]);
    expect(items()[0]).toContain("Linked to a document that was later forgotten");
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("marks merged duplicates only when merged", async () => {
    await mount([entry({ kind: "merged" }, { merged: true }), entry({ kind: "attachment_added" })]);
    const rows = items();
    expect(rows[0]).toContain("From a merged duplicate");
    expect(rows[1]).not.toContain("merged duplicate");
    expect(rows[0]).toContain("Cloud");
  });

  it("lists closing and reopening with date and device", async () => {
    await mount([entry({ kind: "reopened" }), entry({ kind: "closed" }, { merged: true })]);
    const [reopened, closed] = screen.getAllByRole("listitem");
    for (const [row, sentence] of [[reopened!, "Reopened"], [closed!, "Closed"]] as const) {
      expect(row.querySelector(".history-text")?.textContent).toBe(sentence);
      expect(row.querySelector("time")).toHaveAttribute("datetime", new Date(AT).toISOString());
      expect(row).toHaveTextContent("Cloud");
    }
    expect(closed).toHaveTextContent("From a merged duplicate");
    expect(reopened).not.toHaveTextContent("merged duplicate");
  });

  it("renders untrusted text as text", async () => {
    await mount([entry({ kind: "alias_added", alias: "<b>x</b>" }), entry({ kind: "summary_set", summary: "<b>y</b>" })]);
    expect(screen.getByText("Alias added: <b>x</b>")).toBeInTheDocument();
    expect(screen.getByText("<b>y</b>")).toBeInTheDocument();
    expect(document.querySelector("b")).toBeNull();
  });
});
