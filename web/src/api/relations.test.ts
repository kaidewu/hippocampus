import { describe, expect, it, vi } from "vitest";
import type { Relationship } from "../types/api";
import { getRelation, relationQueryOptions } from "./relations";

const api = vi.hoisted(() => ({ apiFetch: vi.fn() }));
vi.mock("./client", async (orig) => ({ ...(await orig<typeof import("./client")>()), apiFetch: api.apiFetch }));

const relationship: Relationship = {
  from: { handle: "n:abc123", name: "Alder", node_type: "Person" },
  edge_type: "friend_of",
  to: { handle: "n:bea777", name: "Bea", node_type: "Person" },
};

describe("relations", () => {
  it("asks with bare keys in stored direction", () => {
    void getRelation(relationship);
    expect(api.apiFetch).toHaveBeenCalledWith("/api/relation?type=friend_of&from=abc123&to=bea777");
  });

  it("keys by the relationship and keeps nothing", () => {
    const options = relationQueryOptions(relationship);
    expect(options.queryKey).toEqual(["relation", "n:abc123", "friend_of", "n:bea777"]);
    expect([options.staleTime, options.gcTime]).toEqual([0, 0]);
  });
});
