use std::collections::HashSet;

use crate::recall::text::window;
use crate::schemas::{RecallDoc, RecallLink, RecallNode, RecallOutput, SemanticState};

pub const HEADER_RESERVE: usize = 96;
pub const EXCERPT_CHARS: usize = 4_000;
pub const MIN_BODY: usize = 200;
pub const SUMMARY_CHARS: usize = 400;
pub const NOTE_CHARS: usize = 300;
pub const AKA_CHARS: usize = 200;
pub const NAMES_SHOWN: usize = 5;

const NODES_HEAD: &str = "## nodes\n";
const LINKS_HEAD: &str = "## links\n";
const DOCS_HEAD: &str = "## docs\n";
const OMITTED_PREFIX: &str = "## omitted (relevant, over budget):";
const OMITTED_SUFFIX: &str = " → read(handle)\n";

pub(crate) fn len(s: &str) -> usize {
    s.chars().count()
}

pub(crate) fn clip(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if matches!(c, '\n' | '\r') { ' ' } else { c })
        .collect();
    if len(&flat) <= max {
        return flat;
    }
    let mut cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

pub fn fmt_k(n: usize) -> String {
    let s = format!("{:.1}k", n as f64 / 1000.0);
    s.replace(".0k", "k")
}

fn listed(items: &[String]) -> String {
    let mut parts: Vec<String> = items.iter().take(NAMES_SHOWN).cloned().collect();
    if items.len() > NAMES_SHOWN {
        parts.push(format!("+{}", items.len() - NAMES_SHOWN));
    }
    parts.join(", ")
}

fn node_line(n: &RecallNode) -> String {
    let mut line = format!("{} {} [{}]", n.handle, n.name, n.node_type);
    if !n.aliases.is_empty() {
        line.push_str(&format!(" aka {}", clip(&listed(&n.aliases), AKA_CHARS)));
    }
    if let Some(s) = &n.summary {
        line.push_str(&format!(": {}", clip(s, SUMMARY_CHARS)));
    }
    line.push('\n');
    line
}

fn link_line(l: &RecallLink) -> String {
    let mut line = format!("{} -{}-> {}", l.from_name, l.edge_type, l.to_name);
    if let Some(n) = &l.note {
        line.push_str(&format!(": {}", clip(n, NOTE_CHARS)));
    }
    line.push('\n');
    line
}

fn doc_meta(d: &RecallDoc) -> String {
    let mut meta = format!("{} {} {}", d.handle, d.date, d.kind);
    if !d.node_names.is_empty() {
        meta.push_str(&format!(" · {}", listed(&d.node_names)));
    }
    meta
}

fn doc_block(d: &RecallDoc, remaining: usize) -> Option<String> {
    let chars: Vec<char> = d.text.chars().collect();
    let total = chars.len();
    let meta = doc_meta(d);
    if remaining < len(&meta) + 2 {
        return None;
    }
    let whole_w = (remaining - len(&meta) - 2).min(EXCERPT_CHARS);
    if total <= whole_w {
        return Some(format!("{meta}\n{}\n", d.text));
    }
    let worst_suffix = len(&format!(" · chars {total}-{total}/{total}"));
    let worst_marker = len(&format!("→ more: read {} offset {total}", d.handle));
    let overhead = len(&meta) + worst_suffix + worst_marker + 5;
    let w = remaining.saturating_sub(overhead).min(EXCERPT_CHARS);
    if w < MIN_BODY.min(total) {
        return None;
    }
    let (a, b) = window(&chars, d.anchor as usize, w);
    let lead = if a > 0 { "…" } else { "" };
    let trail = if b < total { "…" } else { "" };
    let marker = if b < total {
        format!("→ more: read {} offset {b}", d.handle)
    } else {
        format!("→ start: read {}", d.handle)
    };
    let body: String = chars[a..b].iter().collect();
    Some(format!(
        "{meta} · chars {a}-{b}/{total}\n{lead}{body}{trail}\n{marker}\n"
    ))
}

fn cost(head: &str, used: usize, line: &str) -> usize {
    len(line) + if used == 0 { len(head) } else { 0 }
}

fn take(on: &mut bool, used: &mut usize, head: &str, line: &str, cap: usize) {
    let c = cost(head, *used, line);
    if *used + c <= cap {
        *on = true;
        *used += c;
    }
}

fn section(head: &str, lines: &[String], on: &[bool]) -> String {
    let picked: String = lines
        .iter()
        .zip(on)
        .filter(|(_, on)| **on)
        .map(|(l, _)| l.as_str())
        .collect();
    if picked.is_empty() {
        picked
    } else {
        format!("{head}{picked}")
    }
}

fn rendered(nodes: &[RecallNode], on: &[bool]) -> HashSet<String> {
    nodes
        .iter()
        .zip(on)
        .filter(|(_, on)| **on)
        .map(|(n, _)| n.handle.clone())
        .collect()
}

fn omitted_line(handles: &[String], extra: usize, cap: usize) -> Option<String> {
    let worst = format!(" +{} more", handles.len() + extra);
    let mut used = len(OMITTED_PREFIX) + len(&worst) + len(OMITTED_SUFFIX);
    if used > cap {
        return None;
    }
    let mut shown = String::new();
    let mut fit = 0;
    for h in handles {
        let c = len(h) + 1;
        if used + c > cap {
            break;
        }
        used += c;
        shown.push_str(&format!(" {h}"));
        fit += 1;
    }
    let hidden = handles.len() - fit + extra;
    let more = if hidden > 0 {
        format!(" +{hidden} more")
    } else {
        String::new()
    };
    Some(format!("{OMITTED_PREFIX}{shown}{more}{OMITTED_SUFFIX}"))
}

fn header(nodes: usize, docs: usize, used: usize, max: usize, state: SemanticState) -> String {
    format!(
        "# recall · {nodes} nodes · {docs} docs · {}/{} · semantic:{}\n",
        fmt_k(used),
        fmt_k(max),
        state.as_str()
    )
}

pub fn recall_text(out: &RecallOutput) -> String {
    let max = out.max_chars as usize;
    if out.nodes.is_empty() && out.links.is_empty() && out.docs.is_empty() {
        return header(0, 0, len("no matches\n"), max, out.semantic) + "no matches\n";
    }
    let avail = max.saturating_sub(HEADER_RESERVE);
    let reserve = 600.min(avail / 10);

    let node_lines: Vec<String> = out.nodes.iter().map(node_line).collect();
    let mut node_on = vec![false; node_lines.len()];
    let mut n_used = 0;
    for (i, line) in node_lines.iter().enumerate() {
        take(
            &mut node_on[i],
            &mut n_used,
            NODES_HEAD,
            line,
            avail * 25 / 100,
        );
    }

    let link_lines: Vec<String> = out.links.iter().map(link_line).collect();
    let mut link_on = vec![false; link_lines.len()];
    let mut l_used = 0;
    let shown = rendered(&out.nodes, &node_on);
    let both = |l: &RecallLink, shown: &HashSet<String>| {
        shown.contains(&l.from_handle) && shown.contains(&l.to_handle)
    };
    for (i, line) in link_lines.iter().enumerate() {
        if both(&out.links[i], &shown) {
            take(&mut link_on[i], &mut l_used, LINKS_HEAD, line, avail / 10);
        }
    }

    let doc_budget = avail.saturating_sub(n_used + l_used + reserve);
    let mut blocks: Vec<String> = Vec::new();
    let mut skipped_docs: Vec<String> = Vec::new();
    let mut d_used = 0;
    for d in &out.docs {
        let head = if d_used == 0 { len(DOCS_HEAD) } else { 0 };
        let remaining = doc_budget.saturating_sub(d_used + head);
        match doc_block(d, remaining) {
            Some(b) => {
                d_used += head + len(&b);
                blocks.push(b);
            }
            None => skipped_docs.push(d.handle.clone()),
        }
    }

    let mut spare = avail.saturating_sub(reserve + n_used + l_used + d_used);
    for (i, line) in node_lines.iter().enumerate() {
        let c = cost(NODES_HEAD, n_used, line);
        if !node_on[i] && c <= spare {
            node_on[i] = true;
            n_used += c;
            spare -= c;
        }
    }
    let shown = rendered(&out.nodes, &node_on);
    for (i, line) in link_lines.iter().enumerate() {
        let c = cost(LINKS_HEAD, l_used, line);
        if !link_on[i] && both(&out.links[i], &shown) && c <= spare {
            link_on[i] = true;
            l_used += c;
            spare -= c;
        }
    }

    let mut handles = skipped_docs;
    handles.extend(
        out.nodes
            .iter()
            .zip(&node_on)
            .filter(|(_, on)| !**on)
            .map(|(n, _)| n.handle.clone()),
    );
    let extra = out.beyond_caps as usize;
    let omitted = if handles.is_empty() && extra == 0 {
        None
    } else {
        omitted_line(&handles, extra, reserve + spare)
    };

    let docs = if blocks.is_empty() {
        String::new()
    } else {
        format!("{DOCS_HEAD}{}", blocks.concat())
    };
    let body = format!(
        "{}{}{docs}{}",
        section(NODES_HEAD, &node_lines, &node_on),
        section(LINKS_HEAD, &link_lines, &link_on),
        omitted.unwrap_or_default()
    );
    let n_shown = node_on.iter().filter(|on| **on).count();
    header(n_shown, blocks.len(), len(&body), max, out.semantic) + &body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Author, DocKind, NodeType};

    fn node(h: &str, name: &str, summary: Option<&str>) -> RecallNode {
        RecallNode {
            handle: h.to_owned(),
            name: name.to_owned(),
            node_type: NodeType::Person,
            aliases: vec![],
            summary: summary.map(str::to_owned),
        }
    }

    fn link(from: (&str, &str), to: (&str, &str), note: Option<&str>) -> RecallLink {
        RecallLink {
            from_handle: from.0.to_owned(),
            from_name: from.1.to_owned(),
            edge_type: "attends".to_owned(),
            to_handle: to.0.to_owned(),
            to_name: to.1.to_owned(),
            note: note.map(str::to_owned),
        }
    }

    fn doc(h: &str, text: String, anchor: u32) -> RecallDoc {
        RecallDoc {
            handle: h.to_owned(),
            date: "2026-08-02".to_owned(),
            kind: DocKind::Journal,
            author: Author::User,
            client: "cli".to_owned(),
            lang: "en".to_owned(),
            node_names: vec!["Pottery".to_owned()],
            text,
            anchor,
        }
    }

    fn words(n_chars: usize) -> String {
        let mut s = String::new();
        let mut i = 0;
        while s.chars().count() < n_chars {
            s.push_str(&format!("w{i} "));
            i += 1;
        }
        s.chars().take(n_chars).collect()
    }

    fn output(max: u32) -> RecallOutput {
        RecallOutput {
            max_chars: max,
            nodes: vec![],
            links: vec![],
            docs: vec![],
            beyond_caps: 0,
            semantic: SemanticState::Off,
        }
    }

    fn chars(s: &str) -> usize {
        s.chars().count()
    }

    #[test]
    fn exact_snapshot_of_format_example() {
        let mut ana = node(
            "n:7kq2m9",
            "Ana Ruiz",
            Some("Close friend since university,\nworks as a nurse."),
        );
        ana.aliases = vec!["Ani".to_owned(), "Anita".to_owned()];
        let mut pottery = node(
            "n:90fe1k",
            "Pottery",
            Some("Weekend hobby at the community studio."),
        );
        pottery.node_type = NodeType::Theme;
        pottery.aliases = vec!["ceramica".to_owned()];
        let mut out = output(40_000);
        out.nodes = vec![ana, pottery];
        out.links = vec![link(
            ("n:7kq2m9", "Ana Ruiz"),
            ("n:90fe1k", "Pottery"),
            Some("same Saturday class"),
        )];
        let mut d1 = doc("d:x4b8tq", "Went to class again.".to_owned(), 0);
        d1.kind = DocKind::Reflection;
        d1.date = "2026-09-14".to_owned();
        d1.node_names = vec!["Ana Ruiz".to_owned(), "Pottery".to_owned()];
        let d2 = doc("d:k2j8aa", "Glazing day.".to_owned(), 0);
        out.docs = vec![d1, d2];
        let expected = "\
# recall · 2 nodes · 2 docs · 0.5k/40k · semantic:off
## nodes
n:7kq2m9 Ana Ruiz [Person] aka Ani, Anita: Close friend since university, works as a nurse.
n:90fe1k Pottery [Theme] aka ceramica: Weekend hobby at the community studio.
## links
Ana Ruiz -attends-> Pottery: same Saturday class
## docs
d:x4b8tq 2026-09-14 reflection · Ana Ruiz, Pottery
Went to class again.
d:k2j8aa 2026-08-02 journal · Pottery
Glazing day.
";
        let got = recall_text(&out);
        let body = got.split_once('\n').unwrap().1;
        let used = fmt_k(chars(body));
        assert_eq!(got, expected.replace("0.5k", &used));
        assert!(used.ends_with('k'));
    }

    #[test]
    fn fmt_k_cases() {
        assert_eq!(fmt_k(0), "0k");
        assert_eq!(fmt_k(1_200), "1.2k");
        assert_eq!(fmt_k(2_000), "2k");
        assert_eq!(fmt_k(31_200), "31.2k");
        assert_eq!(fmt_k(40_000), "40k");
    }

    #[test]
    fn header_reports_semantic_state() {
        for (state, name) in [
            (SemanticState::Pending, "pending"),
            (SemanticState::On, "on"),
            (SemanticState::Off, "off"),
        ] {
            let mut out = output(40_000);
            out.semantic = state;
            let want =
                format!("# recall · 0 nodes · 0 docs · 0k/40k · semantic:{name}\nno matches\n");
            assert_eq!(recall_text(&out), want);
        }
        let mut out = output(40_000);
        out.semantic = SemanticState::Pending;
        out.nodes = vec![node("n:7kq2m9", "Ana Ruiz", None)];
        assert!(
            recall_text(&out)
                .lines()
                .next()
                .unwrap()
                .ends_with("semantic:pending")
        );
    }

    #[test]
    fn empty_output_says_no_matches() {
        let got = recall_text(&output(40_000));
        assert_eq!(
            got,
            "# recall · 0 nodes · 0 docs · 0k/40k · semantic:off\nno matches\n"
        );
    }

    #[test]
    fn summary_newlines_aliases_and_cuts() {
        let mut n = node(
            "n:aaaaaa",
            "Bea Soto",
            Some(&format!("line one\nline two {}", "x".repeat(600))),
        );
        n.aliases = (1..=8).map(|i| format!("alias{i}")).collect();
        let line = node_line(&n);
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.contains("aka alias1, alias2, alias3, alias4, alias5, +3: line one line two"));
        let summary = line.split_once(": ").unwrap().1;
        assert_eq!(chars(summary.trim_end()), SUMMARY_CHARS);
        assert!(summary.trim_end().ends_with('…'));
        let long_aka = node_line(&RecallNode {
            aliases: vec!["a".repeat(500)],
            ..n.clone()
        });
        assert!(long_aka.contains(&format!("{}…", "a".repeat(AKA_CHARS - 1))));
    }

    #[test]
    fn unused_share_flows_to_docs() {
        let mut out = output(2_000);
        out.nodes = vec![node("n:aaaaaa", "Ana Ruiz", None)];
        out.docs = vec![doc("d:bbbbbb", words(1_500), 0)];
        let got = recall_text(&out);
        assert!(got.contains(&words(1_500)));
        assert!(!got.contains("chars "));
        assert!(chars(&got) <= 2_000);
    }

    fn fat(h: &str, name: &str) -> RecallNode {
        node(h, name, Some(&"s".repeat(400)))
    }

    #[test]
    fn skipped_node_does_not_block_later_ones_and_lands_in_omitted() {
        let mut out = output(2_000);
        out.nodes = vec![
            fat("n:aaaaaa", "Ana Ruiz"),
            fat("n:bbbbbb", "Bea Soto"),
            node("n:cccccc", "Pottery", None),
        ];
        out.docs = vec![doc("d:dddddd", words(9_000), 0)];
        let got = recall_text(&out);
        let nodes = got.split("## docs").next().unwrap();
        assert!(nodes.contains("n:aaaaaa") && nodes.contains("n:cccccc"));
        assert!(!nodes.contains("n:bbbbbb"));
        let omitted = got.lines().last().unwrap();
        assert!(omitted.starts_with("## omitted (relevant, over budget): n:bbbbbb"));
        assert!(omitted.ends_with("→ read(handle)"));
        assert!(chars(&got) <= 2_000);
    }

    #[test]
    fn second_pass_renders_skipped_node_when_docs_leave_space() {
        let mut out = output(2_000);
        out.nodes = vec![fat("n:aaaaaa", "Ana Ruiz"), fat("n:bbbbbb", "Bea Soto")];
        out.docs = vec![doc("d:dddddd", "short".to_owned(), 0)];
        let got = recall_text(&out);
        assert!(got.contains("n:aaaaaa") && got.contains("n:bbbbbb"));
        assert!(!got.contains("## omitted"));
        assert!(got.starts_with("# recall · 2 nodes · 1 docs"));
    }

    #[test]
    fn long_doc_window_and_more_marker() {
        let text = words(41_907);
        let mut out = output(40_000);
        out.docs = vec![doc("d:k2j8aa", text.clone(), 5_200)];
        let got = recall_text(&out);
        let meta = got.lines().find(|l| l.starts_with("d:k2j8aa")).unwrap();
        let range = meta.split("chars ").nth(1).unwrap();
        let (span, total) = range.split_once('/').unwrap();
        let (a, b) = span.split_once('-').unwrap();
        let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
        assert_eq!(total, "41907");
        assert!((3_200..=3_240).contains(&a), "a = {a}");
        assert!((7_160..=7_200).contains(&b), "b = {b}");
        let body = got.lines().nth(3).unwrap();
        let expected: String = text.chars().skip(a).take(b - a).collect();
        assert_eq!(body, format!("…{expected}…"));
        assert_eq!(
            got.lines().last().unwrap(),
            format!("→ more: read d:k2j8aa offset {b}")
        );
    }

    #[test]
    fn window_at_end_gets_start_marker_and_short_doc_is_whole() {
        let mut out = output(40_000);
        out.docs = vec![
            doc("d:k2j8aa", words(10_000), 9_990),
            doc("d:x4b8tq", "tiny entry".to_owned(), 0),
        ];
        let got = recall_text(&out);
        let meta = got.lines().find(|l| l.starts_with("d:k2j8aa")).unwrap();
        assert!(meta.ends_with("/10000"));
        assert!(got.contains("→ start: read d:k2j8aa\n"));
        assert!(!got.contains("→ more: read d:k2j8aa"));
        assert!(got.contains("d:x4b8tq 2026-08-02 journal · Pottery\ntiny entry\n"));
        assert_eq!(got.matches("→").count(), 1);
    }

    #[test]
    fn tiny_budget_shrinks_excerpt_and_keeps_marker() {
        let mut out = output(2_000);
        out.docs = vec![doc("d:k2j8aa", words(41_907), 20_000)];
        let got = recall_text(&out);
        assert!(chars(&got) <= 2_000);
        assert!(chars(&got) > 1_000);
        assert!(got.contains("→ more: read d:k2j8aa offset "));
        assert!(got.starts_with("# recall · 0 nodes · 1 docs"));
    }

    #[test]
    fn doc_too_small_to_fit_goes_to_omitted() {
        let mut out = output(2_000);
        out.docs = vec![
            doc("d:aaaaaa", words(9_000), 0),
            doc("d:bbbbbb", words(9_000), 0),
        ];
        let got = recall_text(&out);
        assert!(got.contains("## omitted (relevant, over budget): d:bbbbbb"));
        assert!(!got.contains("d:bbbbbb 2026"));
    }

    #[test]
    fn omitted_counts_beyond_caps_and_is_absent_when_nothing_cut() {
        let mut out = output(40_000);
        out.nodes = vec![node("n:aaaaaa", "Ana Ruiz", None)];
        assert!(!recall_text(&out).contains("## omitted"));
        out.beyond_caps = 3;
        let got = recall_text(&out);
        assert_eq!(
            got.lines().last().unwrap(),
            "## omitted (relevant, over budget): +3 more → read(handle)"
        );
    }

    #[test]
    fn links_are_never_listed_in_omitted() {
        let mut out = output(2_000);
        out.nodes = vec![
            node("n:aaaaaa", "Ana Ruiz", None),
            fat("n:bbbbbb", "Bea Soto"),
        ];
        out.nodes.push(fat("n:cccccc", "Pottery"));
        out.links = vec![
            link(("n:aaaaaa", "Ana Ruiz"), ("n:cccccc", "Pottery"), None),
            link(
                ("n:aaaaaa", "Ana Ruiz"),
                ("n:aaaaaa", "Ana Ruiz"),
                Some("self"),
            ),
        ];
        out.docs = vec![doc("d:dddddd", words(9_000), 0)];
        let got = recall_text(&out);
        let omitted = got.lines().last().unwrap();
        assert!(omitted.starts_with("## omitted") && !omitted.contains("->"));
        assert!(!omitted.contains("Ana Ruiz"));
        assert!(got.contains("Ana Ruiz -attends-> Ana Ruiz: self"));
    }

    #[test]
    fn link_needs_both_endpoints_rendered() {
        let mut out = output(40_000);
        out.nodes = vec![node("n:aaaaaa", "Ana Ruiz", None)];
        out.links = vec![link(("n:aaaaaa", "Ana Ruiz"), ("n:zzzzzz", "Hidden"), None)];
        assert!(!recall_text(&out).contains("## links"));
    }

    #[test]
    fn multibyte_text_is_counted_in_chars() {
        let text = "ñandú ✨ ".repeat(8_000);
        let mut out = output(2_000);
        out.nodes = vec![node("n:aaaaaa", "Ana Ruiz", Some("Ánxiety ✨ notes"))];
        out.docs = vec![doc("d:k2j8aa", text.clone(), 30_000)];
        let got = recall_text(&out);
        assert!(chars(&got) <= 2_000);
        assert!(got.len() > chars(&got));
        let total = chars(&text);
        assert!(got.contains(&format!("/{total}\n")));
        assert!(got.contains("ñandú ✨"));
    }

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, bound: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize % bound
        }
    }

    fn generated(seed: u64, max: u32) -> RecallOutput {
        let mut r = Lcg(seed);
        let mut out = output(max);
        let summaries = [0, 50, 400, 900];
        for i in 0..r.next(41) {
            let s = summaries[r.next(4)];
            let mut n = node(
                &format!("n:{i:06}"),
                &format!("Név {i} ✨"),
                (s > 0).then(|| "é".repeat(s)).as_deref(),
            );
            n.aliases = (0..r.next(9)).map(|a| format!("alias{a}ñ")).collect();
            out.nodes.push(n);
        }
        for _ in 0..r.next(31).min(if out.nodes.is_empty() { 0 } else { 31 }) {
            let (a, b) = (r.next(out.nodes.len()), r.next(out.nodes.len()));
            let (from, to) = (out.nodes[a].clone(), out.nodes[b].clone());
            let note = "n".repeat(r.next(500));
            out.links.push(link(
                (&from.handle, &from.name),
                (&to.handle, &to.name),
                Some(&note),
            ));
        }
        let lengths = [0, 10, 500, 3_999, 4_001, 20_000, 50_000];
        for i in 0..r.next(16) {
            let len = lengths[r.next(lengths.len())];
            let text: String = "ñandú ✨ word\n".chars().cycle().take(len).collect();
            out.docs
                .push(doc(&format!("d:{i:06}"), text, r.next(len + 1) as u32));
        }
        out.beyond_caps = r.next(50) as u32;
        out
    }

    #[test]
    fn output_never_exceeds_max_chars() {
        for seed in 0..120 {
            for max in [2_000, 2_001, 5_000, 40_000, 48_000] {
                let out = generated(seed, max);
                let got = recall_text(&out);
                assert!(
                    chars(&got) <= max as usize,
                    "seed {seed} max {max}: {} chars",
                    chars(&got)
                );
                assert!(got.ends_with('\n'));
            }
        }
    }
}
