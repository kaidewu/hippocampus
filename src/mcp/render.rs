use crate::domain::validate::check_offset;
use crate::mcp::render_recall::len;
use crate::schemas::{
    CardEdge, DocStatus, DocumentPage, FieldError, LinkDir, NodeCard, NodeStatus, PersonaOutcome,
    PersonaPage, ReadOutput, RememberOutcome, ToolError,
};

pub const NODE_PAGE_CHARS: usize = 10_000;

fn node_status(s: NodeStatus) -> &'static str {
    match s {
        NodeStatus::New => "new",
        NodeStatus::Updated => "updated",
        NodeStatus::Unchanged => "unchanged",
    }
}

pub fn remember_line(o: &RememberOutcome) -> String {
    let mut parts = vec!["ok".to_owned()];
    if let Some(d) = &o.document {
        let status = match d.status {
            DocStatus::New => "new",
            DocStatus::Duplicate => "duplicate",
        };
        parts.push(format!("doc {} {status}", d.handle));
    }
    if !o.nodes.is_empty() {
        let nodes: Vec<String> = o
            .nodes
            .iter()
            .map(|n| {
                format!(
                    "{} {} [{}] {}",
                    n.handle,
                    n.name,
                    n.node_type,
                    node_status(n.status)
                )
            })
            .collect();
        parts.push(format!("nodes {}", nodes.join(", ")));
    }
    let links: Vec<String> = [
        (o.links_new, "new"),
        (o.links_updated, "updated"),
        (o.links_unchanged, "unchanged"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, label)| format!("{n} {label}"))
    .collect();
    if !links.is_empty() {
        parts.push(format!("links {}", links.join(", ")));
    }
    if !o.possible_duplicates.is_empty() {
        let dups: Vec<String> = o
            .possible_duplicates
            .iter()
            .map(|d| {
                format!(
                    "{} ≈ {} {} [{}] {}%",
                    d.handle, d.existing, d.name, d.node_type, d.similarity
                )
            })
            .collect();
        parts.push(format!("possible duplicates: {}", dups.join(", ")));
    }
    parts.join(" · ")
}

fn edge_line(e: &CardEdge) -> String {
    let arrow = match e.dir {
        LinkDir::Out => format!("-{}->", e.edge_type),
        LinkDir::In => format!("<-{}-", e.edge_type),
    };
    let note = e
        .note
        .as_ref()
        .map(|n| format!(": {n}"))
        .unwrap_or_default();
    format!(
        "{arrow} {} {} [{}]{note}",
        e.other_handle, e.other_name, e.other_type
    )
}

fn card_entries(c: &NodeCard) -> Vec<String> {
    let mut head = format!("{} {} [{}]", c.handle, c.name, c.node_type);
    if let Some(date) = &c.closed_on {
        head = format!("{head} closed {date}");
    }
    let mut entries = vec![head];
    if !c.aliases.is_empty() {
        entries.push(format!("aka: {}", c.aliases.join(", ")));
    }
    if let Some(s) = &c.summary {
        entries.push(format!("summary: {s}"));
    }
    if !c.edges.is_empty() {
        entries.push(format!("links ({}):", c.edges.len()));
        entries.extend(c.edges.iter().map(edge_line));
    }
    if !c.docs.is_empty() {
        entries.push(format!("docs ({}):", c.docs.len()));
        entries.extend(
            c.docs
                .iter()
                .map(|d| format!("{} {} {}: {}", d.handle, d.date, d.kind, d.first_line)),
        );
    }
    entries
}

/// Start of the entry holding `pos`, or `pos` itself when that entry is longer than `room`.
/// Entries, not `\n`, mark the breaks: notes and summaries may contain newlines.
fn snap(entries: &[String], pos: usize, room: usize) -> usize {
    let mut start = 0;
    for entry in entries {
        // the joining newline belongs to the entry before it
        let span = len(entry) + 1;
        if pos < start + span {
            return if span > room { pos } else { start };
        }
        start += span;
    }
    pos
}

/// One page of the card, starting at the character `offset` of the full rendered text.
pub fn node_card(c: &NodeCard, offset: u32) -> Result<String, FieldError> {
    let entries = card_entries(c);
    let full = entries.join("\n");
    let total = len(&full);
    let offset = offset as usize;
    check_offset(offset, total).map_err(|issue| FieldError {
        path: "offset".to_owned(),
        code: issue.code,
        message: issue.message,
    })?;
    let marker = |end: usize| format!("→ more: read {} offset {end}", c.handle);
    let room = NODE_PAGE_CHARS.saturating_sub(len(&marker(total)) + 1);
    let start = snap(&entries, offset, room);
    if total - start <= NODE_PAGE_CHARS {
        return Ok(full.chars().skip(start).collect());
    }
    let end = snap(&entries, start + room, room);
    let mut page: String = full.chars().skip(start).take(end - start).collect();
    if !page.ends_with('\n') {
        page.push('\n');
    }
    page.push_str(&marker(end));
    Ok(page)
}

pub fn document_page(p: &DocumentPage) -> String {
    let mut out = format!(
        "{} {} {} · lang {} · author {} · client {}",
        p.handle,
        p.date,
        p.kind,
        p.lang.as_str(),
        p.author,
        p.client
    );
    if !p.nodes.is_empty() {
        let nodes: Vec<String> = p
            .nodes
            .iter()
            .map(|n| format!("{} {}", n.handle, n.name))
            .collect();
        out.push_str(&format!("\nnodes: {}", nodes.join(", ")));
    }
    let tail = match p.next_offset {
        Some(next) => format!("next_offset {next}"),
        None => "end".to_owned(),
    };
    out.push_str(&format!(
        "\nchars {}-{}/{} · {tail}\n{}",
        p.start, p.end, p.total, p.text
    ));
    out
}

pub fn persona_line(o: &PersonaOutcome) -> String {
    match o {
        PersonaOutcome::Written { section, rev } => {
            format!("ok · {} · rev {rev}", section.as_str())
        }
        PersonaOutcome::Unchanged { section, rev } => {
            format!("ok · {} unchanged · rev {rev}", section.as_str())
        }
        PersonaOutcome::Conflict {
            section,
            base_rev,
            rev,
            content,
        } => format!(
            "conflict: {} changed since base_rev {base_rev}; nothing was written. Merge your change into the current text below and call update_persona again with base_rev {rev}.\nrev {rev}\n{}",
            section.as_str(),
            content.as_deref().unwrap_or("(empty)")
        ),
    }
}

pub fn persona_page(p: &PersonaPage) -> String {
    format!(
        "p:{} · rev {}\n{}",
        p.section.as_str(),
        p.rev,
        p.content.as_deref().unwrap_or("(empty)")
    )
}

/// `offset` pages node cards only: document pages arrive already cut by the service.
pub fn read_output(o: &ReadOutput, offset: u32) -> Result<String, FieldError> {
    match o {
        ReadOutput::Node(c) => node_card(c, offset),
        ReadOutput::Document(p) => Ok(document_page(p)),
        ReadOutput::Persona(p) => Ok(persona_page(p)),
    }
}

pub fn error_block(e: &ToolError) -> String {
    match e {
        ToolError::Invalid(issues) => {
            let n = issues.len();
            let mut out = format!(
                "error: invalid input ({n} issue{})",
                if n == 1 { "" } else { "s" }
            );
            for i in issues {
                out.push_str(&format!("\n- {}: {}: {}", i.path, i.code, i.message));
            }
            out
        }
        ToolError::Internal { error_ref } => {
            format!("error: internal: storage failure, nothing was written (ref {error_ref})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{DocKind, ErrorCode, NodeType, PersonaSection};
    use crate::schemas::{CardDoc, PossibleDuplicate};

    fn card(links: usize, docs: usize) -> NodeCard {
        NodeCard {
            handle: "n:hub000".into(),
            name: "Invented Hub".into(),
            node_type: NodeType::Theme,
            aliases: vec!["Hubby".into()],
            summary: Some("Made up for tests.".into()),
            closed_on: None,
            edges: (0..links)
                .map(|i| edge(i, "a made up note ".repeat(3)))
                .collect(),
            docs: (0..docs)
                .map(|i| CardDoc {
                    handle: format!("d:{i:06}"),
                    date: "2026-01-02".into(),
                    kind: DocKind::Reflection,
                    first_line: format!("Invented line {i:04}"),
                })
                .collect(),
        }
    }

    #[test]
    fn closed_date_marks_only_the_first_line() {
        let open = card(0, 0);
        let mut closed = open.clone();
        closed.closed_on = Some("2026-12-31".into());
        assert_eq!(
            node_card(&open, 0).unwrap(),
            "n:hub000 Invented Hub [Theme]\naka: Hubby\nsummary: Made up for tests."
        );
        assert_eq!(
            node_card(&closed, 0).unwrap(),
            "n:hub000 Invented Hub [Theme] closed 2026-12-31\naka: Hubby\nsummary: Made up for tests."
        );
    }

    fn edge(i: usize, note: String) -> CardEdge {
        CardEdge {
            dir: LinkDir::Out,
            edge_type: "related_to".into(),
            other_handle: format!("n:{i:06}"),
            other_name: format!("Thing {i:04}"),
            other_type: NodeType::Theme,
            note: Some(note),
        }
    }

    /// Follows the markers and returns each page without its marker line.
    fn slices(c: &NodeCard) -> Vec<String> {
        let prefix = format!("→ more: read {} offset ", c.handle);
        let mut offset = 0;
        let mut out = Vec::new();
        loop {
            let page = node_card(c, offset).unwrap();
            assert!(len(&page) <= NODE_PAGE_CHARS, "{}", len(&page));
            let Some((body, next)) = page.rsplit_once(&prefix) else {
                out.push(page);
                return out;
            };
            let next: u32 = next.parse().unwrap();
            assert!(next > offset, "{next} after {offset}");
            let slice: String = body.chars().take((next - offset) as usize).collect();
            let rest = &body[slice.len()..];
            assert!(rest.is_empty() || rest == "\n", "{rest:?}");
            assert!(body.ends_with('\n'));
            out.push(slice);
            offset = next;
        }
    }

    fn assert_lossless(c: &NodeCard) -> Vec<String> {
        let pages = slices(c);
        assert_eq!(pages.concat(), card_entries(c).join("\n"));
        pages
    }

    fn assert_whole(pages: &[String], entry: &str) {
        assert_eq!(
            pages.iter().filter(|p| p.contains(entry)).count(),
            1,
            "{entry}"
        );
    }

    #[test]
    fn short_card_is_one_exact_page() {
        assert_eq!(
            node_card(&card(1, 1), 0).unwrap(),
            "n:hub000 Invented Hub [Theme]\naka: Hubby\nsummary: Made up for tests.\nlinks (1):\n-related_to-> n:000000 Thing 0000 [Theme]: a made up note a made up note a made up note \ndocs (1):\nd:000000 2026-01-02 reflection: Invented line 0000"
        );
    }

    #[test]
    fn page_limit_is_inclusive() {
        let mut c = card(1, 1);
        let base = len(&card_entries(&c).join("\n"));
        c.docs[0]
            .first_line
            .push_str(&"x".repeat(NODE_PAGE_CHARS - base));
        assert_eq!(node_card(&c, 0).unwrap(), card_entries(&c).join("\n"));
        c.docs[0].first_line.push('x');
        assert_eq!(assert_lossless(&c).len(), 2);
    }

    #[test]
    fn long_card_pages_break_between_entries() {
        let c = card(300, 300);
        let pages = assert_lossless(&c);
        assert!(pages.len() > 2);
        for entry in card_entries(&c) {
            assert_whole(&pages, &entry);
        }
        assert!(pages[0].starts_with(
            "n:hub000 Invented Hub [Theme]\naka: Hubby\nsummary: Made up for tests.\nlinks (300):\n"
        ));
        let full = pages.concat();
        assert!(full.rfind("-related_to->").unwrap() < full.find("d:000000").unwrap());
    }

    #[test]
    fn note_with_newlines_across_a_limit_stays_whole() {
        let mut c = card(300, 0);
        c.edges = (0..300).map(|i| edge(i, "one\ntwo\n".repeat(20))).collect();
        let pages = assert_lossless(&c);
        for e in &c.edges {
            assert_whole(&pages, &edge_line(e));
        }
        let room = NODE_PAGE_CHARS - len("→ more: read n:hub000 offset 000000") - 1;
        let mut start = 0;
        let straddler = card_entries(&c)
            .into_iter()
            .find(|entry| {
                let found = start + len(entry) >= room;
                if !found {
                    start += len(entry) + 1;
                }
                found
            })
            .unwrap();
        assert!(straddler.chars().take(room - start).any(|ch| ch == '\n'));
    }

    #[test]
    fn entry_as_long_as_the_room_still_advances() {
        let mut c = card(0, 0);
        // marker(total) has five digits here
        let room = NODE_PAGE_CHARS - len("→ more: read n:hub000 offset 00000") - 1;
        for size in [room - 1, room] {
            c.aliases = vec!["a".repeat(size - len("aka: "))];
            c.summary = Some("s".repeat(2_000));
            assert_lossless(&c);
        }
    }

    #[test]
    fn multibyte_text_and_long_handle_stay_within_the_limit() {
        let mut c = card(0, 0);
        c.handle = "n:0123456789abcdef".into();
        c.name = "Ñandú 😀".into();
        c.edges = (0..900).map(|i| edge(i, "é😀".repeat(7))).collect();
        let pages = assert_lossless(&c);
        assert!(pages.len() > 2);
    }

    #[test]
    fn offset_inside_a_link_goes_back_to_its_start() {
        let c = card(300, 0);
        let entries = card_entries(&c);
        let start = u32::try_from(len(&entries[..10].join("\n")) + 1).unwrap();
        assert_eq!(
            node_card(&c, start + 7).unwrap(),
            node_card(&c, start).unwrap()
        );
    }

    #[test]
    fn oversized_alias_line_is_cut_in_place() {
        let mut c = card(2, 2);
        c.aliases = vec!["alias ".repeat(4_000)];
        assert!(assert_lossless(&c).len() > 2);
    }

    #[test]
    fn offset_past_the_end_is_rejected() {
        let c = card(2, 2);
        let total = u32::try_from(len(&card_entries(&c).join("\n"))).unwrap();
        assert!(node_card(&c, total - 1).is_ok());
        for offset in [total, u32::MAX] {
            let e = node_card(&c, offset).unwrap_err();
            assert_eq!(
                (e.path.as_str(), e.code),
                ("offset", ErrorCode::OffsetOutOfRange)
            );
        }
    }

    #[test]
    fn remember_line_lists_possible_duplicates() {
        let dup = |h: &str, e: &str, n: &str, t: NodeType, s: u8| PossibleDuplicate {
            handle: h.into(),
            existing: e.into(),
            name: n.into(),
            node_type: t,
            similarity: s,
        };
        let o = RememberOutcome {
            document: None,
            nodes: vec![],
            links_new: 0,
            links_updated: 0,
            links_unchanged: 0,
            possible_duplicates: vec![
                dup("n:aa11bb", "n:cc22dd", "Pottery", NodeType::Theme, 98),
                dup("n:ee33ff", "n:cc22dd", "Pottery", NodeType::Theme, 91),
            ],
        };
        assert_eq!(
            remember_line(&o),
            "ok · possible duplicates: n:aa11bb ≈ n:cc22dd Pottery [Theme] 98%, n:ee33ff ≈ n:cc22dd Pottery [Theme] 91%"
        );
    }

    #[test]
    fn persona_lines_exact() {
        let s = PersonaSection::Identity;
        let rev = "1765123456789.00003".to_owned();
        let written = PersonaOutcome::Written {
            section: s,
            rev: "1765123456789.00004".into(),
        };
        assert_eq!(
            persona_line(&written),
            "ok · identity · rev 1765123456789.00004"
        );
        let same = PersonaOutcome::Unchanged {
            section: s,
            rev: rev.clone(),
        };
        assert_eq!(
            persona_line(&same),
            "ok · identity unchanged · rev 1765123456789.00003"
        );
        let conflict = |content: Option<&str>| PersonaOutcome::Conflict {
            section: s,
            base_rev: rev.clone(),
            rev: "1765123999999.00000".into(),
            content: content.map(str::to_owned),
        };
        assert_eq!(
            persona_line(&conflict(Some("Calm."))),
            "conflict: identity changed since base_rev 1765123456789.00003; nothing was written. Merge your change into the current text below and call update_persona again with base_rev 1765123999999.00000.\nrev 1765123999999.00000\nCalm."
        );
        assert!(persona_line(&conflict(None)).ends_with("\n(empty)"));
    }

    #[test]
    fn persona_page_exact() {
        let page = |content: Option<&str>| PersonaPage {
            section: PersonaSection::TastesLikes,
            rev: "1765123456789.00003".into(),
            content: content.map(str::to_owned),
        };
        assert_eq!(
            persona_page(&page(Some("Likes tea.\nLikes rain."))),
            "p:tastes_likes · rev 1765123456789.00003\nLikes tea.\nLikes rain."
        );
        assert_eq!(
            persona_page(&page(None)),
            "p:tastes_likes · rev 1765123456789.00003\n(empty)"
        );
    }
}
