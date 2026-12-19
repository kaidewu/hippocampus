import { describe, expect, it } from "vitest";
import { contrastRatio } from "./contrast";

describe("contrastRatio", () => {
  it("black on white is 21 in both orders", () => {
    expect(contrastRatio("#000000", "#FFFFFF")).toBeCloseTo(21, 5);
    expect(contrastRatio("#FFFFFF", "#000000")).toBeCloseTo(21, 5);
  });
  it("matches the measured D4.3 text pair", () => {
    expect(contrastRatio("#221D18", "#F6F2EB")).toBeCloseTo(14.97, 1);
  });
});
