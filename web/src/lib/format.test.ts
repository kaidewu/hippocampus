import { describe, expect, it } from "vitest";
import type { TurnRole } from "../types/api";
import { authorLabel, countLabel, deviceLabel, durationLabel, edgeLabel, localDay, formatWhen, handleKey, kindLabel, langName, oneLine, roleLabel } from "./format";

describe("format", () => {
  it("names languages", () => {
    expect(langName("es")).toBe("Spanish");
    expect(langName("und")).toBe("Undetermined");
    expect(langName("zz")).toBe("zz");
    expect(langName("not a code!")).toBe("not a code!");
  });

  it("labels author and kind", () => {
    expect(authorLabel("user")).toBe("You");
    expect(authorLabel("agent")).toBe("Agent");
    expect(kindLabel("journal")).toBe("Journal");
  });

  it("strips the handle prefix", () => {
    expect(handleKey("n:7kq2m9")).toBe("7kq2m9");
    expect(handleKey("d:x4b8tq")).toBe("x4b8tq");
  });
});

describe("reading helpers", () => {
  it("formats local date-times", () => {
    expect(formatWhen(new Date(2026, 6, 5, 9, 3).getTime())).toBe("2026-07-05 09:03");
    expect(formatWhen(null)).toBe("—");
  });

  it("labels durations", () => {
    expect(durationLabel(0, 90 * 60_000)).toBe("90 min");
    expect(durationLabel(0, 10_000)).toBe("under 1 min");
    expect(durationLabel(null, 5)).toBeNull();
    expect(durationLabel(10, 5)).toBeNull();
  });

  it("collapses whitespace and clips to 140", () => {
    expect(oneLine("a \n\t b   c")).toBe("a b c");
    expect(oneLine("x".repeat(140))).toBe("x".repeat(140));
    expect(oneLine("x".repeat(141))).toBe(`${"x".repeat(140)}…`);
  });

  it("labels roles", () => {
    expect(["user", "assistant", "system", "tool"].map((r) => roleLabel(r as TurnRole))).toEqual([
      "You", "Assistant", "System", "Tool",
    ]);
  });

  it("labels edges, devices and days", () => {
    expect(edgeLabel("friend_of")).toBe("friend of");
    expect(deviceLabel("cloud")).toBe("Cloud");
    expect(deviceLabel("0190f3a2-0000-7000-8000-000000000001")).toBe("Device 0190f3a2");
    expect(localDay(new Date(2025, 2, 14, 9, 30).getTime())).toBe("2025-03-14");
  });

  it("formats counts with a fixed locale", () => {
    expect(countLabel(1204)).toBe("1,204");
  });
});
