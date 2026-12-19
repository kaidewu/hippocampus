use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    System,
    Tool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text { text: String },
    ToolCall { name: String, input: String },
    ToolResult { output: String },
    Thinking { text: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Turn {
    pub role: Role,
    pub at: Option<String>,
    pub subagent: bool,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ParsedTranscript {
    pub preamble: String,
    pub turns: Vec<Turn>,
}

const SUBAGENT_MARK: &str = "_(subag";
const CALL_MARK: &str = "> 🔧 **";
const THINKING_OPEN: &str = "<summary>💭";

fn heading(line: &str) -> Option<(Role, bool)> {
    let rest = line.strip_prefix("### ")?;
    let role = if rest.starts_with('🧑') {
        Role::User
    } else if rest.starts_with('🤖') {
        Role::Assistant
    } else if rest.starts_with('⚙') {
        Role::System
    } else if rest.split_whitespace().next() == Some("tool") {
        Role::Tool
    } else {
        return None;
    };
    Some((role, rest.contains(SUBAGENT_MARK)))
}

fn timestamp(line: &str) -> Option<&str> {
    let inner = line.trim().strip_prefix('`')?.strip_suffix('`')?;
    let year = inner.as_bytes().get(..4)?;
    year.iter().all(u8::is_ascii_digit).then_some(inner)
}

fn tool_call(line: &str) -> Option<Block> {
    let rest = line.strip_prefix(CALL_MARK)?;
    let (name, after) = rest.split_once("**")?;
    let after = after.trim_start();
    let input = after
        .strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .unwrap_or(after);
    Some(Block::ToolCall {
        name: name.to_owned(),
        input: input.to_owned(),
    })
}

fn tool_result(line: &str) -> Option<Block> {
    let rest = line
        .strip_prefix("> ↩️ ")
        .or_else(|| line.strip_prefix("> ↩ "))?;
    let output = match (rest.find('`'), rest.rfind('`')) {
        (Some(a), Some(b)) if a < b => &rest[a + 1..b],
        _ => rest,
    };
    Some(Block::ToolResult {
        output: output.to_owned(),
    })
}

fn thinking(lines: &[&str]) -> Option<(Block, usize)> {
    if lines.first()?.trim() != "<details>" {
        return None;
    }
    let summary = lines.get(1)?.trim();
    if !(summary.starts_with(THINKING_OPEN) && summary.ends_with("</summary>")) {
        return None;
    }
    let end = lines.iter().position(|l| l.trim() == "</details>")?;
    let text = lines[2..end].join("\n").trim().to_owned();
    Some((Block::Thinking { text }, end + 1))
}

fn flush(buf: &mut Vec<&str>, blocks: &mut Vec<Block>) {
    let text = buf.join("\n").trim().to_owned();
    buf.clear();
    if !text.is_empty() {
        blocks.push(Block::Text { text });
    }
}

fn blocks_of(lines: &[&str]) -> Vec<Block> {
    let (mut blocks, mut buf, mut i) = (Vec::new(), Vec::new(), 0);
    while i < lines.len() {
        let line = lines[i];
        if let Some((block, used)) = thinking(&lines[i..]) {
            flush(&mut buf, &mut blocks);
            blocks.push(block);
            i += used;
            continue;
        }
        match tool_call(line).or_else(|| tool_result(line)) {
            Some(block) => {
                flush(&mut buf, &mut blocks);
                blocks.push(block);
            }
            None => buf.push(line),
        }
        i += 1;
    }
    flush(&mut buf, &mut blocks);
    blocks
}

fn strip_separator<'a>(mut body: &'a [&'a str]) -> &'a [&'a str] {
    while body.last().is_some_and(|l| l.trim().is_empty()) {
        body = &body[..body.len() - 1];
    }
    match body.last() {
        Some(l) if l.trim_end() == "---" => &body[..body.len() - 1],
        _ => body,
    }
}

fn turn(role: Role, subagent: bool, body: &[&str]) -> Turn {
    let body = strip_separator(body);
    let first = body.iter().position(|l| !l.trim().is_empty());
    let (at, body) = match first.and_then(|i| timestamp(body[i]).map(|t| (i, t))) {
        Some((i, t)) => (Some(t.to_owned()), &body[i + 1..]),
        None => (None, body),
    };
    Turn {
        role,
        at,
        subagent,
        blocks: blocks_of(body),
    }
}

pub fn parse(text: &str) -> ParsedTranscript {
    let all: Vec<&str> = text.lines().collect();
    let lines = match all.first() {
        Some(l) if l.starts_with("# ") => &all[1..],
        _ => &all[..],
    };
    let heads: Vec<(usize, Role, bool)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| heading(l).map(|(r, s)| (i, r, s)))
        .collect();
    let first = heads.first().map_or(lines.len(), |h| h.0);
    let turns = heads
        .iter()
        .enumerate()
        .map(|(n, &(at, role, sub))| {
            let end = heads.get(n + 1).map_or(lines.len(), |h| h.0);
            turn(role, sub, &lines[at + 1..end])
        })
        .collect();
    ParsedTranscript {
        preamble: strip_separator(&lines[..first])
            .join("\n")
            .trim()
            .to_owned(),
        turns,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> Block {
        Block::Text { text: t.into() }
    }

    const LEGACY: &str = "# Invented session\n\nOpening note\n\n\
### 🧑 Invented Person\n`2026-03-14 10:00`\n\nHello there\n\n---\n\n\
### 🤖 Asistente\n`2026-03-14 10:01`\n\n<details>\n<summary>💭 razonamiento</summary>\n\nthink hard\n\n</details>\n\n\
Answer line\n> 🔧 **Bash** `ls -la`\n> ↩️ resultado: `file.txt`\n\n---\n\n\
### ⚙️ System\n`2026-03-14 10:02`\n\nsetup done\n\n---\n\n\
### tool _(subagente)_\n`2026-03-14 10:03`\n\ntool body\n";

    #[test]
    fn legacy_grammar_roles_times_blocks() {
        let p = parse(LEGACY);
        assert_eq!(p.preamble, "Opening note");
        let roles: Vec<_> = p.turns.iter().map(|t| t.role).collect();
        assert_eq!(
            roles,
            [Role::User, Role::Assistant, Role::System, Role::Tool]
        );
        assert_eq!(p.turns[0].at.as_deref(), Some("2026-03-14 10:00"));
        assert_eq!(p.turns[0].blocks, [text("Hello there")]);
        assert_eq!(
            p.turns[1].blocks,
            [
                Block::Thinking {
                    text: "think hard".into()
                },
                text("Answer line"),
                Block::ToolCall {
                    name: "Bash".into(),
                    input: "ls -la".into()
                },
                Block::ToolResult {
                    output: "file.txt".into()
                },
            ]
        );
        assert_eq!(p.turns[2].blocks, [text("setup done")]);
        assert!(p.turns[3].subagent && !p.turns[0].subagent);
    }

    #[test]
    fn user_label_never_kept() {
        let p = parse(LEGACY);
        assert!(!format!("{p:?}").contains("Invented Person"));
    }

    #[test]
    fn tool_call_with_backticks_inside_input() {
        let p = parse("### 🤖 A\n\n> 🔧 **Bash** `echo `x` done`\n");
        assert_eq!(
            p.turns[0].blocks,
            [Block::ToolCall {
                name: "Bash".into(),
                input: "echo `x` done".into()
            }]
        );
    }

    #[test]
    fn tool_line_without_backticks() {
        let p = parse("### 🤖 A\n\n> 🔧 **Bash** List files\n\n> 🔧 **Bash**\n");
        assert_eq!(
            p.turns[0].blocks,
            [
                Block::ToolCall {
                    name: "Bash".into(),
                    input: "List files".into()
                },
                Block::ToolCall {
                    name: "Bash".into(),
                    input: String::new()
                },
            ]
        );
    }

    #[test]
    fn malformed_tool_line_is_text() {
        let p = parse("### 🤖 A\n\n> 🔧 **Bash no close\n");
        assert_eq!(p.turns[0].blocks, [text("> 🔧 **Bash no close")]);
    }

    #[test]
    fn separator_only_before_heading_or_end() {
        let p = parse("### 🧑 U\n\nabove\n---\nbelow\n\n---\n\n### 🤖 A\n\nreply\n");
        assert_eq!(p.turns[0].blocks, [text("above\n---\nbelow")]);
        assert_eq!(p.turns[1].blocks, [text("reply")]);
    }

    #[test]
    fn thinking_collapsed_and_unterminated_is_text() {
        let open = "<details>\n<summary>💭 r</summary>\nnever closed";
        let p = parse(&format!("### 🤖 A\n\n{open}\n"));
        assert_eq!(p.turns[0].blocks, [text(open)]);
    }

    #[test]
    fn other_details_stay_text() {
        let body = "<details>\n<summary>Notes</summary>\nx\n</details>";
        let p = parse(&format!("### 🤖 A\n\n{body}\n"));
        assert_eq!(p.turns[0].blocks, [text(body)]);
    }

    #[test]
    fn content_heading_stays_text() {
        let p = parse("### 🤖 A\n\n### Plan\nstep\n");
        assert_eq!(p.turns.len(), 1);
        assert_eq!(p.turns[0].blocks, [text("### Plan\nstep")]);
    }

    #[test]
    fn unrecognized_text_is_preamble() {
        let p = parse("# Title\n**User:** hi\n**Assistant:** yo\n");
        assert!(p.turns.is_empty());
        assert_eq!(p.preamble, "**User:** hi\n**Assistant:** yo");
    }

    #[test]
    fn crlf_normalized() {
        let p = parse("### 🧑 U\r\n\r\nline one\r\nline two\r\n");
        assert_eq!(p.turns[0].blocks, [text("line one\nline two")]);
    }

    #[test]
    fn title_line_dropped() {
        assert_eq!(parse("# Only a title\n"), ParsedTranscript::default());
        assert_eq!(parse("#hashtag\n").preamble, "#hashtag");
    }

    #[test]
    fn subagent_flag_any_language() {
        for mark in ["_(subagente)_", "_(subagent)_"] {
            let p = parse(&format!("### 🤖 A {mark}\n\nx\n"));
            assert!(p.turns[0].subagent);
        }
    }
    fn jsonl(lines: &[serde_json::Value]) -> Vec<u8> {
        lines
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn contract_v1_roundtrip() {
        use serde_json::json;
        let raw = jsonl(&[
            json!({"type":"user","message":{"content":"List the invented files"}}),
            json!({"type":"assistant","message":{"content":[
                {"type":"text","text":"Checking now."},
                {"type":"tool_use","name":"Bash","input":{"command":"ls invented"}},
                {"type":"tool_use","name":"Read","input":{}}]}}),
            json!({"type":"user","message":{"content":"x".repeat(crate::domain::transcript::TEXT_MAX_BYTES)}}),
        ]);
        let t = crate::domain::transcript::normalize(&raw);
        let p = parse(&t.text);
        assert_eq!(p.turns.len(), 3);
        assert_eq!(p.turns[0].role, Role::User);
        assert_eq!(p.turns[0].blocks, [text("List the invented files")]);
        assert_eq!(p.turns[1].role, Role::Assistant);
        assert_eq!(
            p.turns[1].blocks[1..],
            [
                Block::ToolCall {
                    name: "Bash".into(),
                    input: "ls invented".into()
                },
                Block::ToolCall {
                    name: "Read".into(),
                    input: String::new()
                },
            ]
        );
        assert_eq!(p.turns[1].blocks[0], text("Checking now."));
        let Some(Block::Text { text: last }) = p.turns[2].blocks.last() else {
            panic!("no text block");
        };
        assert!(last.ends_with("> ✂ transcript truncated; the raw JSONL is kept"));
    }
}
