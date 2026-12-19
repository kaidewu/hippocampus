use crate::schemas::{
    CardEdge, DocStatus, DocumentPage, LinkDir, NodeCard, NodeStatus, PersonaOutcome, PersonaPage,
    ReadOutput, RememberOutcome, ToolError,
};

pub const CARD_CAP: usize = 40_000;
const FOOTER_RESERVE: usize = 48;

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

pub fn node_card(c: &NodeCard) -> String {
    let mut out = format!("{} {} [{}]", c.handle, c.name, c.node_type);
    if !c.aliases.is_empty() {
        out.push_str(&format!("\naka: {}", c.aliases.join(", ")));
    }
    if let Some(s) = &c.summary {
        out.push_str(&format!("\nsummary: {s}"));
    }
    let mut used = out.chars().count();
    let (mut links_hidden, mut docs_hidden) = (0, 0);
    let mut full = false;
    let mut add = |out: &mut String, line: String, hidden: &mut usize| {
        let cost = line.chars().count() + 1;
        if full || used + cost > CARD_CAP - FOOTER_RESERVE {
            full = true;
            *hidden += 1;
            return;
        }
        used += cost;
        out.push('\n');
        out.push_str(&line);
    };
    if !c.edges.is_empty() {
        add(&mut out, format!("links ({}):", c.edges.len()), &mut 0);
        for e in &c.edges {
            add(&mut out, edge_line(e), &mut links_hidden);
        }
    }
    if !c.docs.is_empty() {
        add(&mut out, format!("docs ({}):", c.docs.len()), &mut 0);
        for d in &c.docs {
            let line = format!("{} {} {}: {}", d.handle, d.date, d.kind, d.first_line);
            add(&mut out, line, &mut docs_hidden);
        }
    }
    let hidden: Vec<String> = [(links_hidden, "links"), (docs_hidden, "docs")]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, label)| format!("+{n} {label}"))
        .collect();
    if !hidden.is_empty() {
        out.push_str(&format!("\n{} not shown", hidden.join(", ")));
    }
    out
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

pub fn read_output(o: &ReadOutput) -> String {
    match o {
        ReadOutput::Node(c) => node_card(c),
        ReadOutput::Document(p) => document_page(p),
        ReadOutput::Persona(p) => persona_page(p),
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
    use crate::domain::{NodeType, PersonaSection};
    use crate::schemas::PossibleDuplicate;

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
