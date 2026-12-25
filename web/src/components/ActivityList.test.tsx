import { RouterProvider, createMemoryHistory, createRootRoute, createRouter } from "@tanstack/react-router";
import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { ActivityEntry } from "../types/api";
import { ActivityList } from "./ActivityList";

const alder = { handle: "n:alder1", name: "Alder", node_type: "Person" as const };
const bea = { handle: "n:bea2", name: "Bea", node_type: "Person" as const };
const at = (d: number, h: number) => new Date(2026, 2, d, h, 5).getTime();
const entry = (over: Partial<ActivityEntry>): ActivityEntry => ({
  at: at(2, 9), device: "0193abcd-0000-7000-8000-000000000000", client: null, entity: "node", op: "create", forgotten: false, subject: null, ...over,
});

async function show(entries: ActivityEntry[], devices = [{ id: "0193abcd-0000-7000-8000-000000000000", name: "laptop" }]) {
  const router = createRouter({
    routeTree: createRootRoute({ component: () => <ActivityList entries={entries} devices={devices} /> }),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  render(<RouterProvider router={router} />);
  await screen.findAllByRole("heading", { level: 2 });
}

describe("ActivityList", () => {
  it("groups by local day with headings", async () => {
    await show([entry({ at: at(3, 10) }), entry({ at: at(2, 9) }), entry({ at: at(2, 8) })]);
    expect(screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent)).toEqual(["2026-03-03", "2026-03-02"]);
  });

  it("writes one sentence per subject kind", async () => {
    await show([
      entry({ subject: { kind: "node", node: alder } }),
      entry({ entity: "document", subject: { kind: "document", document: { handle: "d:j1", date: "2026-03-02", kind: "journal" } } }),
      entry({ entity: "edge", subject: { kind: "link", edge_type: "knows", src: bea, dst: alder } }),
      entry({ entity: "persona", op: "set", subject: { kind: "persona", section: "tastes_likes" } }),
      entry({ entity: "conversation", op: "set", subject: { kind: "conversation", id: "c1" } }),
    ]);
    const text = screen.getAllByRole("listitem").map((li) => li.textContent);
    expect(text[0]).toContain("Created entity Alder (Person)");
    expect(text[1]).toContain("Saved 2026-03-02 Journal");
    expect(text[2]).toContain("Linked Bea knows Alder");
    expect(text[3]).toContain("Set persona: Preferences");
    expect(screen.getByRole("link", { name: "Preferences" })).toHaveAttribute("href", "/persona");
    expect(text[4]).toContain("Captured a conversation");
    expect(screen.getAllByRole("link", { name: "Alder" })[0]).toHaveAttribute("href", "/nodes/alder1");
    expect(screen.getByRole("link", { name: "Captured a conversation" })).toHaveAttribute("href", "/conversations/c1");
  });

  it("forgotten rows show content erased and no link", async () => {
    await show([entry({ entity: "document", op: "redact", forgotten: true, subject: { kind: "node", node: alder } })]);
    const row = screen.getByRole("listitem");
    expect(row).toHaveTextContent("Document forgotten");
    expect(row).toHaveTextContent("content erased");
    expect(within(row).queryByRole("link")).toBeNull();
  });

  it("device name from facets else label; client only when present", async () => {
    await show([entry({ client: "zq-canary-client" }), entry({ device: "desk-unknown" })], [{ id: "0193abcd-0000-7000-8000-000000000000", name: "laptop" }]);
    const [a, b] = screen.getAllByRole("listitem");
    expect(a).toHaveTextContent("laptop");
    expect(a).toHaveTextContent("zq-canary-client");
    expect(b).toHaveTextContent("desk-unknown");
    expect(b).not.toHaveTextContent("zq-canary");
  });
});
