import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { ParsedTranscript } from "../types/api";
import { Transcript } from "./Transcript";

const long = `${"word ".repeat(80)}end`;

const full: ParsedTranscript = {
  preamble: "",
  turns: [
    { role: "user", at: null, subagent: false, blocks: [{ type: "text", text: "Hello there" }] },
    {
      role: "assistant", at: null, subagent: true,
      blocks: [
        { type: "thinking", text: "private musings" },
        { type: "text", text: "Line one\nLine two" },
        { type: "tool_call", name: "Read", input: long },
      ],
    },
    { role: "tool", at: null, subagent: false, blocks: [{ type: "tool_result", output: "ok output" }] },
    { role: "system", at: "2026-07-05T09:03:00", subagent: false, blocks: [{ type: "text", text: "sys" }] },
  ],
};

describe("Transcript", () => {
  it("labels roles and never shows heading labels", () => {
    render(<Transcript transcript={full} />);
    const heads = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(heads).toEqual(["You", "Assistant · subagent", "Tool", "System 09:03"]);
    expect(document.body.textContent).not.toContain("Invented Person");
  });

  it.each([
    ["user", false, "You", "turn turn-user"],
    ["user", true, "Prompt · subagent", "turn"],
    ["assistant", false, "Assistant", "turn"],
    ["assistant", true, "Assistant · subagent", "turn"],
    ["system", false, "System", "turn turn-aside"],
    ["tool", false, "Tool", "turn turn-aside"],
  ] as const)("%s (subagent %s) reads %s", (role, subagent, heading, classes) => {
    const turn = { role, at: null, subagent, blocks: [{ type: "text" as const, text: "invented" }] };
    render(<Transcript transcript={{ preamble: "", turns: [turn] }} />);
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(heading);
    expect(screen.getByRole("article").className).toBe(classes);
  });

  it("clips tool summaries to one line and expands the full text", () => {
    const { container } = render(<Transcript transcript={full} />);
    const call = container.querySelector("details.tool-line") as HTMLDetailsElement;
    const args = call.querySelector(".tool-args") as HTMLElement;
    expect(args.textContent?.trim().endsWith("…")).toBe(true);
    expect(args.textContent).not.toContain("end");
    expect(call.querySelector(".tool-full")?.textContent).toBe(long);
    expect(call.open).toBe(false);
    (call.querySelector("summary") as HTMLElement).click();
    expect(call.open).toBe(true);
    expect(call.querySelector(".tool-name")?.textContent?.trim()).toBe("Read");
  });

  it("opens a tool line when its summary is clicked", () => {
    const { container } = render(<Transcript transcript={full} />);
    const call = container.querySelectorAll("details.tool-line")[1] as HTMLDetailsElement;
    expect(call.querySelector(".tool-tag")?.textContent).toBe("Result");
    (call.querySelector("summary") as HTMLElement).click();
    expect(call.open).toBe(true);
  });

  it("collapses thinking under Reasoning", () => {
    const { container } = render(<Transcript transcript={full} />);
    const think = container.querySelector("details.thinking") as HTMLDetailsElement;
    expect(think.open).toBe(false);
    expect(think.querySelector("summary")?.textContent).toBe("Reasoning");
    expect(think.querySelector(".turn-text")?.textContent).toBe("private musings");
  });

  it("renders a preamble-only transcript as one reading block", () => {
    const { container } = render(<Transcript transcript={{ preamble: "just a note", turns: [] }} />);
    expect(container.querySelectorAll(".turn-text")).toHaveLength(1);
    expect(container.querySelector(".turn")).toBeNull();
    expect(screen.getByText("just a note")).toBeInTheDocument();
  });

  it("renders nothing for an empty transcript", () => {
    const { container } = render(<Transcript transcript={{ preamble: "", turns: [] }} />);
    expect(container.querySelector(".turn-text, .turn")).toBeNull();
  });

  it("keeps untrusted text as text", () => {
    const evil = "<b>x</b><script>";
    const t: ParsedTranscript = {
      preamble: evil,
      turns: [{ role: "user", at: null, subagent: false, blocks: [
        { type: "text", text: evil }, { type: "tool_call", name: "<i>n</i>", input: evil },
        { type: "tool_result", output: evil }, { type: "thinking", text: evil },
      ] }],
    };
    const { container } = render(<Transcript transcript={t} />);
    expect(container.textContent).toContain(evil);
    expect(container.querySelector("b, script, i")).toBeNull();
  });

  it("gives text blocks the reading class and keeps line breaks in the text", () => {
    const { container } = render(<Transcript transcript={full} />);
    const blocks = [...container.querySelectorAll(".turn > .turn-text")];
    expect(blocks.map((b) => b.textContent)).toContain("Line one\nLine two");
  });
});
