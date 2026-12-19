import { describe, expect, it } from "vitest";
import { NODE_TYPES, typeFamily, typeLabel } from "./nodeTypes";

const RUST_TYPES = [
  "Self", "Person", "Place", "Event", "Theme", "Emotion", "Goal",
  "OpenThread", "Value", "Term", "Routine", "Health", "Item", "Brand",
];

describe("nodeTypes", () => {
  it("matches the closed Rust list", () => {
    expect([...NODE_TYPES].sort()).toEqual([...RUST_TYPES].sort());
  });

  it("maps every type to a family 1-6", () => {
    for (const t of NODE_TYPES) expect([1, 2, 3, 4, 5, 6]).toContain(typeFamily(t));
    expect(typeFamily("Person")).toBe(1);
    expect(typeFamily("OpenThread")).toBe(3);
    expect(typeFamily("Brand")).toBe(6);
  });

  it("labels with spaces", () => {
    expect(typeLabel("OpenThread")).toBe("Open thread");
    expect(typeLabel("Place")).toBe("Place");
  });
});
