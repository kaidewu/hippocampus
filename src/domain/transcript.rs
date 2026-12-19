use serde_json::{Map, Value};

pub const TEXT_MAX_BYTES: usize = 2 * 1024 * 1024;
pub const CLIENT: &str = "claude-code";
const TRUNCATED: &str = "\n> ✂ transcript truncated; the raw JSONL is kept\n";
const UNTITLED: &str = "Untitled session";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub title: String,
    pub text: String,
    pub turns: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub skipped_lines: u64,
}

pub fn valid_session_id(s: &str) -> bool {
    let mut b = s.bytes();
    s.len() <= 128
        && b.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn cap(mut text: String) -> String {
    if text.len() <= TEXT_MAX_BYTES {
        return text;
    }
    let mut at = TEXT_MAX_BYTES - TRUNCATED.len();
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    text.truncate(at);
    text.push_str(TRUNCATED);
    text
}

const SUMMARY_KEYS: [&str; 8] = [
    "description",
    "file_path",
    "path",
    "url",
    "query",
    "pattern",
    "command",
    "prompt",
];
const SKIP_PREFIXES: [&str; 8] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
    "<task-notification>",
];
const SUMMARY_MAX: usize = 120;
const TITLE_MAX: usize = 80;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    User,
    Assistant,
}

fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let mut out: String = flat.chars().take(max).collect();
    out.push('…');
    out
}

fn tool_line(name: &str, input: Option<&Map<String, Value>>) -> String {
    let hint = input.and_then(|i| {
        SUMMARY_KEYS.iter().find_map(|k| {
            i.get(*k)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
    });
    match hint {
        Some(h) => format!(
            "> 🔧 **{}** {}",
            one_line(name, 64),
            one_line(h, SUMMARY_MAX)
        ),
        None => format!("> 🔧 **{}**", one_line(name, 64)),
    }
}

fn ms(ts: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|d| d.timestamp_millis())
}

fn flag(o: &Map<String, Value>, k: &str) -> bool {
    o.get(k).and_then(Value::as_bool).unwrap_or(false)
}
fn text<'a>(o: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

fn parts_of(role: Role, content: Option<&Value>) -> Vec<String> {
    match content {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|b| match text(b, "type")? {
                "text" => text(b, "text").map(str::to_owned),
                "tool_use" | "server_tool_use" if role == Role::Assistant => Some(tool_line(
                    text(b, "name").unwrap_or("tool"),
                    b.get("input").and_then(Value::as_object),
                )),
                "image" => Some("[image]".into()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn normalize(raw: &[u8]) -> Transcript {
    let (mut body, mut started_at, mut ended_at, mut skipped_lines) =
        (String::new(), None::<i64>, None::<i64>, 0u64);
    let (mut ai, mut custom, mut first_user): (Option<String>, Option<String>, Option<String>) =
        (None, None, None);
    let mut turns: Vec<(Role, Vec<String>)> = Vec::new();
    for line in raw.split(|b| *b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(Value::Object(rec)) = serde_json::from_slice::<Value>(line) else {
            skipped_lines += 1;
            continue;
        };
        let role = match text(&rec, "type") {
            Some("ai-title") => {
                ai = text(&rec, "aiTitle")
                    .filter(|t| !t.trim().is_empty())
                    .map(str::to_owned)
                    .or(ai);
                continue;
            }
            Some("custom-title") => {
                custom = text(&rec, "customTitle")
                    .filter(|t| !t.trim().is_empty())
                    .map(str::to_owned)
                    .or(custom);
                continue;
            }
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => continue,
        };
        if flag(&rec, "isMeta") || flag(&rec, "isSidechain") || flag(&rec, "isCompactSummary") {
            continue;
        }
        let content = rec
            .get("message")
            .and_then(Value::as_object)
            .and_then(|m| m.get("content"));
        let mut parts = parts_of(role, content);
        parts.retain(|p| {
            let t = p.trim_start();
            !t.is_empty() && !SKIP_PREFIXES.iter().any(|x| t.starts_with(x))
        });
        if parts.is_empty() {
            continue;
        }
        if let Some(t) = text(&rec, "timestamp").and_then(ms) {
            started_at = Some(started_at.map_or(t, |s| s.min(t)));
            ended_at = Some(ended_at.map_or(t, |e| e.max(t)));
        }
        if role == Role::User && first_user.is_none() {
            first_user = parts
                .iter()
                .find(|p| p.as_str() != "[image]")
                .map(|p| one_line(p, TITLE_MAX));
        }
        match turns.last_mut() {
            Some((r, ps)) if *r == role => ps.extend(parts),
            _ => turns.push((role, parts)),
        }
    }
    let named = |t: Option<String>| t.map(|t| one_line(&t, 200)).filter(|t| !t.is_empty());
    let title = named(custom)
        .or(named(ai))
        .or(first_user)
        .unwrap_or_else(|| UNTITLED.into());
    for (i, (role, parts)) in turns.iter().enumerate() {
        if i > 0 {
            body.push_str("\n---\n\n");
        }
        body.push_str(match role {
            Role::User => "### 🧑 User\n\n",
            Role::Assistant => "### 🤖 Assistant\n\n",
        });
        body.push_str(&parts.join("\n\n"));
        body.push('\n');
    }
    Transcript {
        title,
        text: cap(body),
        turns: turns.len() as i64,
        started_at,
        ended_at,
        skipped_lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn jl(lines: &[serde_json::Value]) -> Vec<u8> {
        lines
            .iter()
            .map(|l| format!("{l}\n"))
            .collect::<String>()
            .into_bytes()
    }
    fn user(c: serde_json::Value) -> serde_json::Value {
        json!({"type":"user","message":{"content":c}})
    }
    fn asst(c: serde_json::Value) -> serde_json::Value {
        json!({"type":"assistant","message":{"content":[c]}})
    }
    fn txt(t: &str) -> serde_json::Value {
        json!({"type":"text","text":t})
    }

    fn fixture() -> Transcript {
        normalize(include_bytes!(
            "../../tests/fixtures/transcript/kite-day.jsonl"
        ))
    }

    #[test]
    fn turns_merge_and_alternate() {
        let t = normalize(&jl(&[
            user(json!("hi")),
            asst(txt("a1")),
            asst(json!({"type":"tool_use","name":"Bash","input":{}})),
            user(json!([{"type":"tool_result","content":"x"}])),
            asst(txt("a2")),
            user(json!("bye")),
        ]));
        assert_eq!(t.turns, 3);
        assert!(t.text.contains("a1\n\n> 🔧 **Bash**\n\na2"));
    }

    #[test]
    fn drops_thinking_and_tool_results() {
        let t = normalize(&jl(&[
            user(json!("q")),
            asst(json!({"type":"thinking","thinking":"hidden"})),
            asst(json!({"type":"advisor_tool_result","content":"adv"})),
            user(json!([{"type":"tool_result","content":"secret"}])),
        ]));
        assert!(
            !t.text.contains("hidden") && !t.text.contains("adv") && !t.text.contains("secret")
        );
        assert_eq!(t.turns, 1);
    }

    #[test]
    fn skips_meta_sidechain_compact_and_wrappers() {
        let mut lines = vec![user(json!("keep"))];
        for flag in ["isMeta", "isSidechain", "isCompactSummary"] {
            let mut r = user(json!("flagged"));
            r[flag] = json!(true);
            lines.push(r);
        }
        let mut non_bool = user(json!("nonbool"));
        non_bool["isMeta"] = json!("yes");
        lines.push(non_bool);
        for w in [
            "<command-name>x",
            "<local-command-stdout>x",
            "<bash-stdout>x",
            "<task-notification>x",
        ] {
            lines.push(user(json!(w)));
        }
        let t = normalize(&jl(&lines));
        assert!(t.text.contains("keep") && t.text.contains("nonbool"));
        assert!(
            !t.text.contains("flagged") && !t.text.contains("command") && !t.text.contains("bash")
        );
        assert!(!t.text.contains("notification"));
    }

    #[test]
    fn tool_line_uses_first_hint_and_caps() {
        let long = "x".repeat(130);
        let t = normalize(&jl(&[asst(json!({"type":"tool_use","name":"Bash",
            "input":{"command":"ls","description":format!("a\nb  {long}")}}))]));
        let line = t.text.lines().find(|l| l.starts_with("> 🔧")).unwrap();
        assert!(line.starts_with("> 🔧 **Bash** a b xxx"));
        assert!(line.ends_with('…'));
        assert_eq!(line.chars().count(), "> 🔧 **Bash** ".chars().count() + 121);
    }

    #[test]
    fn image_placeholder() {
        let t = normalize(&jl(&[user(
            json!([{"type":"image","source":{}}, txt("see")]),
        )]));
        assert!(t.text.contains("[image]\n\nsee"));
    }

    #[test]
    fn title_precedence() {
        let u = user(json!("first words"));
        let ai = json!({"type":"ai-title","aiTitle":"AI"});
        let custom = json!({"type":"custom-title","customTitle":"Mine"});
        let blank = json!({"type":"custom-title","customTitle":"  "});
        assert_eq!(
            normalize(&jl(&[u.clone(), ai.clone(), custom.clone()])).title,
            "Mine"
        );
        assert_eq!(
            normalize(&jl(&[u.clone(), custom, blank.clone(), ai.clone()])).title,
            "Mine"
        );
        assert_eq!(normalize(&jl(&[u.clone(), blank.clone(), ai])).title, "AI");
        assert_eq!(normalize(&jl(&[u, blank])).title, "first words");
        assert_eq!(normalize(b"").title, "Untitled session");
    }

    #[test]
    fn times_are_min_max_across_offsets() {
        let mk = |ts: &str| json!({"type":"user","timestamp":ts,"message":{"content":"x"}});
        let t = normalize(&jl(&[
            mk("2026-01-02T10:00:00.000Z"),
            mk("2026-01-02T10:00:09.000+02:00"),
            mk("garbage"),
        ]));
        assert_eq!(t.started_at, Some(1_767_340_809_000));
        assert_eq!(t.ended_at, Some(1_767_348_000_000));
    }

    #[test]
    fn tolerates_drift_lines() {
        let t = fixture();
        assert_eq!(t.skipped_lines, 2);
        assert_eq!(t.title, "Kite day plan");
        assert!(t.turns > 0);
        for leak in [
            "secret output",
            "hidden",
            "caveat",
            "/clear",
            "BLOBLEAK",
            "being continued",
        ] {
            assert!(!t.text.contains(leak), "{leak}");
        }
        assert!(t.text.contains("Look at this.") && t.text.contains("[image]"));
    }

    #[test]
    fn zero_turns_when_only_noise() {
        let t = normalize(&jl(&[
            json!({"type":"mode"}),
            json!({"type":"api-request-blob","message":{"role":"user","content":"x"}}),
        ]));
        assert_eq!((t.turns, t.text.as_str()), (0, ""));
    }

    #[test]
    fn text_cap_cuts_at_char_boundary_with_marker() {
        let big = "é".repeat(TEXT_MAX_BYTES);
        let t = normalize(&jl(&[user(json!(big))]));
        assert!(t.text.len() <= TEXT_MAX_BYTES);
        assert!(t.text.ends_with(TRUNCATED));
        assert_eq!(t.turns, 1);
    }

    #[test]
    fn contract_v1_markers() {
        let t = normalize(&jl(&[user(json!("q")), asst(txt("a"))]));
        assert_eq!(t.text, "### 🧑 User\n\nq\n\n---\n\n### 🤖 Assistant\n\na\n");
    }

    #[test]
    fn valid_session_id_cases() {
        for bad in ["", "../x", "a/b", "a\0b", "-a", &"a".repeat(129)] {
            assert!(!valid_session_id(bad), "{bad:?}");
        }
        for ok in [
            "0b5f3c1e-7a42-4d19-9c53-2f6e8a1d4b70",
            "a",
            &"a".repeat(128),
        ] {
            assert!(valid_session_id(ok));
        }
    }
}
