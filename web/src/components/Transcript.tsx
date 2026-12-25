import type { ParsedTranscript, Turn, TurnBlock } from "../types/api";
import { oneLine, roleLabel } from "../lib/format";

function clock(at: string): string {
  if (!/\d{2}:\d{2}/.test(at)) return at;
  const d = new Date(at);
  if (Number.isNaN(d.getTime())) return at;
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

function ToolLine({ tag, name, text }: { tag: string; name?: string; text: string }) {
  return (
    <details className="tool-line">
      <summary>
        <span className="tool-tag">{tag}</span>
        {name !== undefined && <span className="tool-name"> {name}</span>}
        <span className="tool-args"> {oneLine(text)}</span>
      </summary>
      <div className="tool-full">{text}</div>
    </details>
  );
}

function Block({ block }: { block: TurnBlock }) {
  switch (block.type) {
    case "text":
      return <div className="turn-text">{block.text}</div>;
    case "tool_call":
      return <ToolLine tag="Tool" name={block.name} text={block.input} />;
    case "tool_result":
      return <ToolLine tag="Result" text={block.output} />;
    case "thinking":
      return (
        <details className="thinking">
          <summary>Reasoning</summary>
          <div className="turn-text">{block.text}</div>
        </details>
      );
  }
}

function TurnView({ turn, index }: { turn: Turn; index: number }) {
  const id = `turn-${index}`;
  const owner = turn.role === "user" && !turn.subagent;
  const aside = turn.role === "system" || turn.role === "tool";
  const delegated = turn.role === "user" && turn.subagent;
  return (
    <article className={owner ? "turn turn-user" : aside ? "turn turn-aside" : "turn"} aria-labelledby={id}>
      <h2 id={id} className="turn-head">
        {delegated ? "Prompt" : roleLabel(turn.role)}
        {turn.at && <> <time>{clock(turn.at)}</time></>}
        {turn.subagent && " · subagent"}
      </h2>
      {turn.blocks.map((block, i) => (
        <Block key={i} block={block} />
      ))}
    </article>
  );
}

export function Transcript({ transcript }: { transcript: ParsedTranscript }) {
  return (
    <div className="transcript">
      {transcript.preamble && <div className="turn-text preamble">{transcript.preamble}</div>}
      {transcript.turns.map((turn, i) => (
        <TurnView key={i} turn={turn} index={i} />
      ))}
    </div>
  );
}
