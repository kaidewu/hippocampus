use std::collections::HashMap;

use crate::recall::text::{excerpt, window};
use crate::schemas::{RecallDoc, RecallLink, RecallNode, RecallOutput, SemanticState};

pub const HEADER_RESERVE: usize = 96;
pub const EXCERPT_CHARS: usize = 1_200;
/// Passage of a `## more` document line, ellipses included.
pub const MORE_EXCERPT_CHARS: usize = 160;
const MORE_SUMMARY_CHARS: usize = 120;
const MORE_NAMES: usize = 2;
const DETAIL_NODES: usize = 8;
const DETAIL_LINKS: usize = 10;
const DETAIL_DOCS: usize = 3;
const MORE_NODES: usize = 32;
const MORE_DOCS: usize = 17;
pub const SUMMARY_CHARS: usize = 400;
pub const NOTE_CHARS: usize = 300;
pub const AKA_CHARS: usize = 200;
pub const NAMES_SHOWN: usize = 5;

const NODES_HEAD: &str = "## nodes\n";
const LINKS_HEAD: &str = "## links\n";
const DOCS_HEAD: &str = "## docs\n";
const MORE_HEAD: &str = "## more\n";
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

fn listed(items: &[String], max: usize) -> String {
    let mut parts: Vec<String> = items.iter().take(max).cloned().collect();
    if items.len() > max {
        parts.push(format!("+{}", items.len() - max));
    }
    parts.join(", ")
}

fn node_head(n: &RecallNode) -> String {
    let mut head = format!("{} {} [{}]", n.handle, n.name, n.node_type);
    if let Some(day) = &n.closed_on {
        head.push_str(&format!(" closed {day}"));
    }
    head
}

fn node_line(n: &RecallNode) -> String {
    let mut line = node_head(n);
    if !n.aliases.is_empty() {
        line.push_str(&format!(
            " aka {}",
            clip(&listed(&n.aliases, NAMES_SHOWN), AKA_CHARS)
        ));
    }
    if let Some(s) = &n.summary {
        line.push_str(&format!(": {}", clip(s, SUMMARY_CHARS)));
    }
    line.push('\n');
    line
}

fn node_more_line(n: &RecallNode) -> String {
    let mut line = node_head(n);
    if let Some(s) = &n.summary {
        line.push_str(&format!(": {}", clip(s, MORE_SUMMARY_CHARS)));
    }
    line.push('\n');
    line
}

fn doc_more_line(d: &RecallDoc) -> String {
    let mut line = format!("{} {}", d.handle, d.date);
    if !d.node_names.is_empty() {
        line.push_str(&format!(" · {}", listed(&d.node_names, MORE_NAMES)));
    }
    let passage = excerpt(&d.text, d.anchor, MORE_EXCERPT_CHARS - 2);
    if !passage.is_empty() {
        line.push_str(&format!(" · {}", clip(&passage, MORE_EXCERPT_CHARS)));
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
        meta.push_str(&format!(" · {}", listed(&d.node_names, NAMES_SHOWN)));
    }
    meta
}

fn doc_block(d: &RecallDoc) -> String {
    let chars: Vec<char> = d.text.chars().collect();
    let total = chars.len();
    let meta = doc_meta(d);
    if total <= EXCERPT_CHARS {
        return format!("{meta}\n{}\n", d.text);
    }
    let (a, b) = window(&chars, d.anchor as usize, EXCERPT_CHARS);
    let lead = if a > 0 { "…" } else { "" };
    let trail = if b < total { "…" } else { "" };
    let marker = if b < total {
        format!("→ more: read {} offset {b}", d.handle)
    } else {
        format!("→ start: read {}", d.handle)
    };
    let body: String = chars[a..b].iter().collect();
    format!("{meta} · chars {a}-{b}/{total}\n{lead}{body}{trail}\n{marker}\n")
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Detail,
    More,
}

/// `nodes` and `docs` are index-parallel to the input; `None` means not placed as an entry.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderedRecall {
    pub text: String,
    pub nodes: Vec<Option<Tier>>,
    pub docs: Vec<Option<Tier>>,
}

pub fn recall_text(out: &RecallOutput) -> String {
    render_recall(out).text
}

#[derive(Clone, Copy)]
enum Slot {
    Node(usize),
    Doc(usize),
}

struct Entry {
    detail: String,
    more: String,
    detail_len: usize,
    more_len: usize,
    tier: Option<Tier>,
}

impl Entry {
    fn new(detail: String, more: String) -> Self {
        Self {
            detail_len: len(&detail),
            more_len: len(&more),
            detail,
            more,
            tier: None,
        }
    }
}

struct LinkEntry {
    line: String,
    len: usize,
    endpoints: Option<(usize, usize)>,
    on: bool,
}

struct Layout {
    nodes: Vec<Entry>,
    docs: Vec<Entry>,
    links: Vec<LinkEntry>,
}

fn section_len(head: &str, lines: impl Iterator<Item = usize>) -> usize {
    match lines.sum::<usize>() {
        0 => 0,
        n => len(head) + n,
    }
}

fn section<'a>(head: &str, lines: impl Iterator<Item = &'a str>) -> String {
    let picked: String = lines.collect();
    if picked.is_empty() {
        picked
    } else {
        format!("{head}{picked}")
    }
}

fn alternate(nodes: impl Iterator<Item = usize>, docs: impl Iterator<Item = usize>) -> Vec<Slot> {
    let mut nodes = nodes.map(Slot::Node);
    let mut docs = docs.map(Slot::Doc);
    let mut slots = Vec::new();
    loop {
        let (node, doc) = (nodes.next(), docs.next());
        if node.is_none() && doc.is_none() {
            return slots;
        }
        slots.extend(node.into_iter().chain(doc));
    }
}

fn in_tier(entries: &[Entry], tier: Option<Tier>) -> impl Iterator<Item = usize> {
    entries
        .iter()
        .enumerate()
        .filter(move |(_, e)| e.tier == tier)
        .map(|(i, _)| i)
}

fn not_detail(entries: &[Entry]) -> impl Iterator<Item = usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.tier != Some(Tier::Detail))
        .map(|(i, _)| i)
}

impl Layout {
    fn new(out: &RecallOutput) -> Self {
        let by_handle: HashMap<&str, usize> = out
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.handle.as_str(), i))
            .collect();
        Self {
            nodes: out
                .nodes
                .iter()
                .map(|n| Entry::new(node_line(n), node_more_line(n)))
                .collect(),
            docs: out
                .docs
                .iter()
                .map(|d| Entry::new(doc_block(d), doc_more_line(d)))
                .collect(),
            links: out
                .links
                .iter()
                .map(|l| {
                    let line = link_line(l);
                    LinkEntry {
                        len: len(&line),
                        line,
                        endpoints: by_handle
                            .get(l.from_handle.as_str())
                            .copied()
                            .zip(by_handle.get(l.to_handle.as_str()).copied()),
                        on: false,
                    }
                })
                .collect(),
        }
    }

    fn entry(&mut self, slot: Slot) -> &mut Entry {
        match slot {
            Slot::Node(i) => &mut self.nodes[i],
            Slot::Doc(i) => &mut self.docs[i],
        }
    }

    // ponytail: recomputed per attempt, O(n^2) over at most 250 entries plus links
    fn size(&self) -> usize {
        let detail = |head, entries: &[Entry]| {
            section_len(
                head,
                entries
                    .iter()
                    .filter(|e| e.tier == Some(Tier::Detail))
                    .map(|e| e.detail_len),
            )
        };
        detail(NODES_HEAD, &self.nodes)
            + section_len(
                LINKS_HEAD,
                self.links.iter().filter(|l| l.on).map(|l| l.len),
            )
            + detail(DOCS_HEAD, &self.docs)
            + section_len(
                MORE_HEAD,
                self.nodes
                    .iter()
                    .chain(&self.docs)
                    .filter(|e| e.tier == Some(Tier::More))
                    .map(|e| e.more_len),
            )
    }

    fn place(&mut self, slot: Slot, tier: Tier, limit: usize) -> bool {
        let previous = self.entry(slot).tier.replace(tier);
        let fits = self.size() <= limit;
        if !fits {
            self.entry(slot).tier = previous;
        }
        fits
    }

    /// Pins and `focus` nodes stay in detail at any budget; their lines are clipped to fit.
    fn force(&mut self, count: usize, limit: usize) {
        let forced = &mut self.nodes[..count];
        for e in forced.iter_mut() {
            e.tier = Some(Tier::Detail);
        }
        if self.size() <= limit {
            return;
        }
        let mut left = limit.saturating_sub(len(NODES_HEAD));
        for (i, e) in self.nodes[..count].iter_mut().enumerate() {
            let share = left / (count - i);
            if e.detail_len > share {
                let line = clip(e.detail.trim_end_matches('\n'), share.saturating_sub(1));
                e.detail = line + "\n";
                e.detail_len = len(&e.detail);
            }
            left = left.saturating_sub(e.detail_len);
        }
    }

    fn fill_links(&mut self, limit: usize, max_links: usize) {
        let mut on = self.links.iter().filter(|l| l.on).count();
        for i in 0..self.links.len() {
            if on >= max_links {
                return;
            }
            let link = &self.links[i];
            let shown = |n: usize| self.nodes[n].tier == Some(Tier::Detail);
            if link.on || !link.endpoints.is_some_and(|(a, b)| shown(a) && shown(b)) {
                continue;
            }
            self.links[i].on = true;
            if self.size() <= limit {
                on += 1;
            } else {
                self.links[i].on = false;
            }
        }
    }

    fn body(&self) -> String {
        let detail = |e: &&Entry| e.tier == Some(Tier::Detail);
        let more = alternate(
            in_tier(&self.nodes, Some(Tier::More)),
            in_tier(&self.docs, Some(Tier::More)),
        );
        [
            section(
                NODES_HEAD,
                self.nodes.iter().filter(detail).map(|e| e.detail.as_str()),
            ),
            section(
                LINKS_HEAD,
                self.links.iter().filter(|l| l.on).map(|l| l.line.as_str()),
            ),
            section(
                DOCS_HEAD,
                self.docs.iter().filter(detail).map(|e| e.detail.as_str()),
            ),
            section(
                MORE_HEAD,
                more.iter().map(|slot| match *slot {
                    Slot::Node(i) => self.nodes[i].more.as_str(),
                    Slot::Doc(i) => self.docs[i].more.as_str(),
                }),
            ),
        ]
        .concat()
    }
}

pub fn render_recall(out: &RecallOutput) -> RenderedRecall {
    let max = out.max_chars as usize;
    if out.nodes.is_empty() && out.links.is_empty() && out.docs.is_empty() {
        return RenderedRecall {
            text: header(0, 0, len("no matches\n"), max, out.semantic) + "no matches\n",
            nodes: Vec::new(),
            docs: Vec::new(),
        };
    }
    let avail = max.saturating_sub(HEADER_RESERVE);
    let body = avail - 600.min(avail / 10);
    let mut layout = Layout::new(out);
    let (n_nodes, n_docs) = (out.nodes.len(), out.docs.len());

    let forced = (out.forced_nodes as usize).min(n_nodes);
    layout.force(forced, body);

    let detail_limit = layout.size().max(body - body / 2);
    let targets = alternate(
        forced..DETAIL_NODES.min(n_nodes),
        0..DETAIL_DOCS.min(n_docs),
    );
    for slot in targets {
        layout.place(slot, Tier::Detail, detail_limit);
    }
    layout.fill_links(detail_limit, DETAIL_LINKS);

    let more = alternate(
        not_detail(&layout.nodes).take(MORE_NODES),
        not_detail(&layout.docs).take(MORE_DOCS),
    );
    for slot in more {
        layout.place(slot, Tier::More, body);
    }
    layout.fill_links(body, DETAIL_LINKS);

    let promotable = alternate(not_detail(&layout.nodes), not_detail(&layout.docs));
    for slot in promotable {
        layout.place(slot, Tier::Detail, body);
    }

    let unplaced = alternate(in_tier(&layout.nodes, None), in_tier(&layout.docs, None));
    for slot in unplaced {
        layout.place(slot, Tier::More, body);
    }
    layout.fill_links(body, usize::MAX);

    let handles: Vec<String> = alternate(in_tier(&layout.nodes, None), in_tier(&layout.docs, None))
        .into_iter()
        .map(|slot| match slot {
            Slot::Node(i) => out.nodes[i].handle.clone(),
            Slot::Doc(i) => out.docs[i].handle.clone(),
        })
        .collect();
    let extra = out.beyond_caps as usize;
    let omitted = if handles.is_empty() && extra == 0 {
        None
    } else {
        omitted_line(&handles, extra, avail.saturating_sub(layout.size()))
    };

    let text = layout.body() + &omitted.unwrap_or_default();
    let tiers = |entries: &[Entry]| entries.iter().map(|e| e.tier).collect::<Vec<_>>();
    let (nodes, docs) = (tiers(&layout.nodes), tiers(&layout.docs));
    let placed = |v: &[Option<Tier>]| v.iter().flatten().count();
    RenderedRecall {
        text: header(placed(&nodes), placed(&docs), len(&text), max, out.semantic) + &text,
        nodes,
        docs,
    }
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
            closed_on: None,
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
            forced_nodes: 0,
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
        out.docs = vec![doc("d:bbbbbb", words(1_200), 0)];
        let got = recall_text(&out);
        assert!(got.contains(&words(1_200)));
        assert!(!got.contains("chars "));
        assert!(chars(&got) <= 2_000);
    }

    fn fat(h: &str, name: &str) -> RecallNode {
        node(h, name, Some(&"s".repeat(400)))
    }

    fn long_named(i: usize) -> RecallNode {
        fat(&format!("n:{i:06}"), &format!("{i:03}{}", "ñ".repeat(197)))
    }

    fn long_docs(n: usize) -> Vec<RecallDoc> {
        (0..n)
            .map(|i| doc(&format!("d:{i:06}"), words(3_000), 0))
            .collect()
    }

    fn more_section(text: &str) -> &str {
        let (_, tail) = text.split_once(MORE_HEAD).unwrap();
        tail.split(OMITTED_PREFIX).next().unwrap()
    }

    #[test]
    fn exact_snapshot_of_both_tiers() {
        let mut out = output(2_000);
        out.nodes = vec![
            fat("n:aaaaaa", "Ana Ruiz"),
            fat("n:bbbbbb", "Bea Soto"),
            fat("n:cccccc", "Pottery"),
            fat("n:dddddd", "Kiln Fair"),
            fat("n:eeeeee", "Studio"),
        ];
        out.links = vec![link(
            ("n:aaaaaa", "Ana Ruiz"),
            ("n:bbbbbb", "Bea Soto"),
            None,
        )];
        out.docs = vec![
            doc("d:ffffff", "Glazing day.".to_owned(), 0),
            doc("d:gggggg", "é".repeat(2_000), 0),
        ];
        out.beyond_caps = 2;
        let full = "s".repeat(400);
        let short = format!("{}…", "s".repeat(119));
        let passage = format!("{}…", "é".repeat(158));
        let body = format!(
            "\
## nodes
n:aaaaaa Ana Ruiz [Person]: {full}
n:bbbbbb Bea Soto [Person]: {full}
## links
Ana Ruiz -attends-> Bea Soto
## docs
d:ffffff 2026-08-02 journal · Pottery
Glazing day.
## more
n:cccccc Pottery [Person]: {short}
d:gggggg 2026-08-02 · Pottery · {passage}
n:dddddd Kiln Fair [Person]: {short}
n:eeeeee Studio [Person]: {short}
## omitted (relevant, over budget): +2 more → read(handle)
"
        );
        let head = format!(
            "# recall · 5 nodes · 2 docs · {}/2k · semantic:off\n",
            fmt_k(chars(&body))
        );
        assert_eq!(recall_text(&out), head + &body);
    }

    #[test]
    fn one_line_entries_respect_their_limits() {
        let mut n = node("n:aaaaaa", "Ana Ruiz", Some(&"ñ\n".repeat(300)));
        n.aliases = vec!["Ani".to_owned()];
        let line = node_more_line(&n);
        assert_eq!(line.matches('\n').count(), 1);
        assert!(!line.contains("aka"));
        let summary = line.trim_end().split_once(": ").unwrap().1;
        assert_eq!(chars(summary), MORE_SUMMARY_CHARS);
        assert_eq!(
            node_more_line(&node("n:aaaaaa", "Ana Ruiz", None)),
            "n:aaaaaa Ana Ruiz [Person]\n"
        );

        let mut d = doc("d:bbbbbb", "ñandú ✨\n".repeat(200), 700);
        d.node_names = ["Ana Ruiz", "Bea Soto", "Pottery"]
            .map(str::to_owned)
            .to_vec();
        let line = doc_more_line(&d);
        assert_eq!(line.matches('\n').count(), 1);
        let passage = line
            .trim_end()
            .strip_prefix("d:bbbbbb 2026-08-02 · Ana Ruiz, Bea Soto, +1 · ")
            .expect(&line);
        assert!(chars(passage) <= MORE_EXCERPT_CHARS, "{}", chars(passage));
        assert!(passage.starts_with('…') && passage.ends_with('…'));
        d.node_names.clear();
        d.text = "Short\nentry.".to_owned();
        assert_eq!(doc_more_line(&d), "d:bbbbbb 2026-08-02 · Short entry.\n");
    }

    #[test]
    fn closed_thread_is_marked_in_both_tiers() {
        let mut thread = node("n:aaaaaa", "Fix the shed roof", Some("It leaks."));
        thread.node_type = NodeType::OpenThread;
        thread.aliases = vec!["roof".to_owned()];
        assert_eq!(
            node_line(&thread),
            "n:aaaaaa Fix the shed roof [OpenThread] aka roof: It leaks.\n"
        );
        assert_eq!(
            node_more_line(&thread),
            "n:aaaaaa Fix the shed roof [OpenThread]: It leaks.\n"
        );
        thread.closed_on = Some("2026-12-31".to_owned());
        assert_eq!(
            node_line(&thread),
            "n:aaaaaa Fix the shed roof [OpenThread] closed 2026-12-31 aka roof: It leaks.\n"
        );
        assert_eq!(
            node_more_line(&thread),
            "n:aaaaaa Fix the shed roof [OpenThread] closed 2026-12-31: It leaks.\n"
        );
    }

    #[test]
    fn closed_marks_count_against_every_budget() {
        let mut out = output(2_000);
        out.nodes = (0..60)
            .map(|i| RecallNode {
                node_type: NodeType::OpenThread,
                closed_on: Some("2026-12-31".to_owned()),
                ..long_named(i)
            })
            .collect();
        out.forced_nodes = 10;
        out.docs = long_docs(6);
        for max in [2_000, 20_000, 48_000] {
            out.max_chars = max;
            let got = recall_text(&out);
            assert!(chars(&got) <= max as usize, "{max}: {}", chars(&got));
            if max > 2_000 {
                assert!(got.contains("[OpenThread] closed 2026-12-31"), "{max}");
            }
        }
    }

    #[test]
    fn detail_targets_are_met_and_more_gets_its_half() {
        let mut out = output(20_000);
        out.nodes = (0..60).map(long_named).collect();
        out.docs = long_docs(30);
        out.links = (0..12)
            .map(|i| {
                link(
                    (&out.nodes[i % 8].handle, "Ana Ruiz"),
                    (&out.nodes[(i + 1) % 8].handle, "Bea Soto"),
                    Some(&"n".repeat(40)),
                )
            })
            .collect();
        let got = render_recall(&out);
        assert!(got.text.matches(" -attends-> ").count() >= DETAIL_LINKS);
        assert!(got.nodes[..8].iter().all(|t| *t == Some(Tier::Detail)));
        assert!(got.docs[..3].iter().all(|t| *t == Some(Tier::Detail)));
        let avail = 20_000 - HEADER_RESERVE;
        let body = avail - 600;
        let more = chars(more_section(&got.text));
        // promotion may move one line up out of the leftover space
        assert!(more + 2 * 400 >= body / 2, "{more}");
        assert!(chars(&got.text) <= 20_000);
    }

    #[test]
    fn forced_nodes_stay_in_detail_at_any_budget() {
        let mut out = output(2_000);
        out.nodes = (0..12).map(long_named).collect();
        out.forced_nodes = 10;
        out.docs = long_docs(3);
        for max in [2_000, 20_000] {
            out.max_chars = max;
            let got = render_recall(&out);
            assert!(got.nodes[..10].iter().all(|t| *t == Some(Tier::Detail)));
            for n in &out.nodes[..10] {
                let start = format!("{} ", n.handle);
                assert!(got.text.lines().any(|l| l.starts_with(&start)), "{max}");
            }
            assert!(chars(&got.text) <= max as usize);
        }
    }

    #[test]
    fn fourth_document_leads_the_documents_of_more() {
        let mut out = output(20_000);
        out.nodes = (0..60).map(long_named).collect();
        out.docs = long_docs(6);
        let got = render_recall(&out);
        assert!(got.docs[..3].iter().all(|t| *t == Some(Tier::Detail)));
        assert_eq!(got.docs[3], Some(Tier::More));
        let first = more_section(&got.text)
            .lines()
            .find(|l| l.starts_with("d:"))
            .unwrap();
        assert!(first.starts_with("d:000003 "), "{first}");
    }

    #[test]
    fn promotion_follows_rank_and_skips_what_does_not_fit() {
        let mut out = output(5_000);
        out.nodes = (0..16)
            .map(|i| fat(&format!("n:{i:06}"), "Pottery"))
            .collect();
        out.nodes.push(node("n:zzzzzz", "Ana Ruiz", None));
        let got = render_recall(&out);
        let fats = &got.nodes[..16];
        let promoted = fats
            .iter()
            .take_while(|t| **t == Some(Tier::Detail))
            .count();
        assert!(promoted > DETAIL_NODES / 2, "{promoted}");
        assert!(fats[promoted..].iter().all(|t| *t == Some(Tier::More)));
        assert!(promoted < 16);
        assert_eq!(got.nodes[16], Some(Tier::Detail));
    }

    #[test]
    fn skipped_entries_are_omitted_and_a_later_short_one_still_fits() {
        let mut out = output(2_000);
        out.nodes = (0..30)
            .map(|i| fat(&format!("n:{i:06}"), "Pottery"))
            .collect();
        out.nodes.push(node("n:zzzzzz", "Ana Ruiz", None));
        let got = render_recall(&out);
        assert_eq!(got.nodes[20], None);
        assert!(got.nodes[30].is_some());
        let omitted = got.text.lines().last().unwrap();
        assert!(omitted.starts_with(&format!("{OMITTED_PREFIX} n:")));
        assert!(chars(&got.text) <= 2_000);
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
        assert!((4_600..=4_640).contains(&a), "a = {a}");
        assert!((5_760..=5_800).contains(&b), "b = {b}");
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
    fn tiny_budget_promotes_a_full_excerpt_with_its_marker() {
        let mut out = output(2_000);
        out.docs = vec![doc("d:k2j8aa", words(41_907), 20_000)];
        let got = recall_text(&out);
        assert!(chars(&got) <= 2_000);
        assert!(chars(&got) > 1_000);
        assert!(got.contains("→ more: read d:k2j8aa offset "));
        assert!(got.starts_with("# recall · 0 nodes · 1 docs"));
    }

    #[test]
    fn entries_that_fit_neither_tier_go_to_omitted() {
        let mut out = output(2_000);
        out.docs = long_docs(20);
        let got = render_recall(&out);
        assert_eq!(got.docs[19], None);
        let omitted = got.text.lines().last().unwrap();
        assert!(omitted.starts_with("## omitted (relevant, over budget): d:"));
        assert!(!got.text.contains("d:000019 2026"));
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
        out.nodes.push(node("n:cccccc", "Pottery", None));
        out.nodes
            .extend((0..30).map(|i| fat(&format!("n:{i:06}"), "Kiln Fair")));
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
        for i in 0..r.next(161) {
            let s = summaries[r.next(4)];
            let mut n = node(
                &format!("n:{i:06}"),
                &format!("Név {i} ✨{}", "ñ".repeat(r.next(2) * 190)),
                (s > 0).then(|| "é".repeat(s)).as_deref(),
            );
            n.aliases = (0..r.next(9)).map(|a| format!("alias{a}ñ")).collect();
            out.nodes.push(n);
        }
        out.forced_nodes = r.next(11).min(out.nodes.len()) as u32;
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
        let lengths = [0, 10, 500, 1_199, 1_201, 3_000, 50_000];
        for i in 0..r.next(101) {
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
        let budgets: Vec<u32> = (2_000..=48_000)
            .step_by(1_500)
            .chain([2_001, 47_999, 48_000])
            .collect();
        for seed in 0..120 {
            let mut out = generated(seed, 2_000);
            for &max in &budgets {
                out.max_chars = max;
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

    #[test]
    fn every_entry_is_placed_once_listed_or_counted() {
        for seed in 0..120 {
            let mut out = generated(seed, 2_000);
            for max in [2_000, 8_000, 20_000, 48_000] {
                out.max_chars = max;
                let got = render_recall(&out);
                if got.nodes.is_empty() && got.docs.is_empty() {
                    continue;
                }
                let omitted = got
                    .text
                    .lines()
                    .find(|l| l.starts_with(OMITTED_PREFIX))
                    .and_then(|l| l.strip_prefix(OMITTED_PREFIX))
                    .and_then(|l| l.strip_suffix(OMITTED_SUFFIX.trim_end()))
                    .unwrap_or_default();
                let (listed, counted) = match omitted.split_once(" +") {
                    Some((listed, rest)) => {
                        let n = rest.strip_suffix(" more").unwrap();
                        (listed, n.parse::<usize>().unwrap())
                    }
                    None => (omitted, 0),
                };
                let listed: Vec<&str> = listed.split_whitespace().collect();
                let handles = out
                    .nodes
                    .iter()
                    .map(|n| &n.handle)
                    .chain(out.docs.iter().map(|d| &d.handle));
                let mut placed = 0;
                for (h, tier) in handles.zip(got.nodes.iter().chain(&got.docs)) {
                    let start = format!("{h} ");
                    let lines = got.text.lines().filter(|l| l.starts_with(&start)).count();
                    assert_eq!(lines, usize::from(tier.is_some()), "seed {seed} {max} {h}");
                    assert!(tier.is_none() || !listed.contains(&h.as_str()));
                    placed += lines;
                }
                assert_eq!(
                    placed + listed.len() + counted,
                    out.nodes.len() + out.docs.len() + out.beyond_caps as usize,
                    "seed {seed} max {max}"
                );
            }
        }
    }

    #[test]
    fn placement_marks_every_placed_entry_as_detail() {
        let mut out = output(40_000);
        out.nodes = vec![node("n:aaaaaa", "Ana Ruiz", None)];
        out.docs = vec![doc("d:bbbbbb", "short".to_owned(), 0)];
        let got = render_recall(&out);
        assert_eq!(got.nodes, [Some(Tier::Detail)]);
        assert_eq!(got.docs, [Some(Tier::Detail)]);
        assert_eq!(got.text, recall_text(&out));
    }

    #[test]
    fn omitted_entries_are_not_placed() {
        let mut out = output(2_000);
        out.nodes = (0..30).map(long_named).collect();
        let got = render_recall(&out);
        assert_eq!(got.nodes[0], Some(Tier::Detail));
        assert_eq!(got.nodes[29], None);
        let omitted = got.text.lines().last().unwrap();
        assert!(omitted.starts_with(OMITTED_PREFIX) && omitted.contains(" more "));
        assert!(!got.text.contains("n:000029 "));
    }

    #[test]
    fn empty_result_places_nothing() {
        let got = render_recall(&output(40_000));
        assert!(got.nodes.is_empty() && got.docs.is_empty());
    }

    #[test]
    fn placement_matches_input_and_header_counts() {
        let placed = |v: &[Option<Tier>]| v.iter().filter(|t| t.is_some()).count();
        for seed in 0..120 {
            for max in [2_000, 8_000, 20_000, 48_000] {
                let out = generated(seed, max);
                let got = render_recall(&out);
                if out.nodes.is_empty() && out.links.is_empty() && out.docs.is_empty() {
                    assert!(got.nodes.is_empty() && got.docs.is_empty());
                    continue;
                }
                assert_eq!(got.nodes.len(), out.nodes.len());
                assert_eq!(got.docs.len(), out.docs.len());
                let want = format!(
                    "# recall · {} nodes · {} docs",
                    placed(&got.nodes),
                    placed(&got.docs)
                );
                assert!(got.text.starts_with(&want), "seed {seed} max {max}");
            }
        }
    }
}
