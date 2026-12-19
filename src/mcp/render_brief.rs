use super::render_recall::{AKA_CHARS, SUMMARY_CHARS, clip, len};
use crate::domain::PersonaSection;
use crate::schemas::{BriefOutput, BriefSelf, BriefTerm};

pub const BRIEF_CAP: usize = 20_000;
const NAME_CHARS: usize = 200;
const CUT_ORDER: [PersonaSection; 6] = [
    PersonaSection::TastesLikes,
    PersonaSection::IdeologyValues,
    PersonaSection::Identity,
    PersonaSection::DislikesBoundaries,
    PersonaSection::CommunicationPatterns,
    PersonaSection::Profile,
];

struct Slot {
    section: Option<PersonaSection>,
    text: String,
    omitted: Option<String>,
}

impl Slot {
    fn plain(text: String) -> Self {
        Self {
            section: None,
            text,
            omitted: None,
        }
    }

    fn persona(
        section: PersonaSection,
        head: String,
        rev: Option<&str>,
        body: Option<&str>,
    ) -> Self {
        let body = body.filter(|b| !b.is_empty());
        let key = section.as_str();
        let shown = rev.map_or(head.clone(), |r| format!("{head} · rev {r}"));
        Self {
            section: Some(section),
            text: format!("{shown}\n{}\n", body.unwrap_or("(empty)")),
            omitted: body
                .map(|b| format!("{head} · omitted, {} chars → read(\"p:{key}\")\n", len(b))),
        }
    }
}

fn self_block(s: &BriefSelf) -> String {
    let tail = match s.summary.as_deref().filter(|t| !t.is_empty()) {
        Some(t) => format!(": {}", clip(t, SUMMARY_CHARS)),
        None => String::new(),
    };
    format!("## self\n{} {}{tail}\n", s.handle, s.name)
}

fn term_line(t: &BriefTerm) -> String {
    let mut line = String::new();
    if !t.aliases.is_empty() {
        let quoted: Vec<String> = t.aliases.iter().map(|a| format!("\"{a}\"")).collect();
        line.push_str(&format!("{} → ", clip(&quoted.join(", "), AKA_CHARS)));
    }
    line.push_str(&clip(&t.name, NAME_CHARS));
    if let Some(s) = t.summary.as_deref().filter(|s| !s.is_empty()) {
        line.push_str(&format!(": {}", clip(s, SUMMARY_CHARS)));
    }
    line.push('\n');
    line
}

fn footer(dropped: usize) -> String {
    format!("+{dropped} terms not shown (over 20k) → recall(\"<expression>\")\n")
}

fn slots(out: &BriefOutput) -> Vec<Slot> {
    let mut v = vec![
        Slot::plain(format!(
            "# brief · {} nodes · {} docs · {} terms\n",
            out.nodes,
            out.docs,
            out.terms.len()
        )),
        Slot::persona(
            PersonaSection::Profile,
            "## profile (user-only)".to_owned(),
            None,
            out.profile.as_deref(),
        ),
    ];
    if let Some(s) = &out.self_node {
        v.push(Slot::plain(self_block(s)));
    }
    for s in &out.sections {
        v.push(Slot::persona(
            s.section,
            format!("## {}", s.section.as_str()),
            Some(&s.rev),
            s.content.as_deref(),
        ));
    }
    let empty = if out.terms.is_empty() {
        "(empty)\n"
    } else {
        ""
    };
    v.push(Slot::plain(format!(
        "## lexicon ({})\n{empty}",
        out.terms.len()
    )));
    v
}

pub fn brief_text(out: &BriefOutput) -> String {
    let mut slots = slots(out);
    let lines: Vec<String> = out.terms.iter().map(term_line).collect();
    let mut total: usize = slots.iter().map(|s| len(&s.text)).sum::<usize>()
        + lines.iter().map(|l| len(l)).sum::<usize>();
    for key in CUT_ORDER {
        if total <= BRIEF_CAP {
            break;
        }
        let slot = slots.iter_mut().find(|s| s.section == Some(key));
        if let Some(slot) = slot
            && let Some(omitted) = slot.omitted.take()
        {
            total = total - len(&slot.text) + len(&omitted);
            slot.text = omitted;
        }
    }
    let mut kept = lines.len();
    let reserve = |dropped: usize| {
        if dropped == 0 {
            0
        } else {
            len(&footer(dropped))
        }
    };
    while kept > 0 && total + reserve(lines.len() - kept) > BRIEF_CAP {
        kept -= 1;
        total -= len(&lines[kept]);
    }
    let mut text: String = slots.iter().map(|s| s.text.as_str()).collect();
    text.extend(lines[..kept].iter().map(String::as_str));
    if kept < lines.len() {
        text.push_str(&footer(lines.len() - kept));
    }
    debug_assert!(len(&text) <= BRIEF_CAP);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schemas::BriefSection;

    const ZERO: &str = "0000000000000.00000";

    fn sections(contents: [Option<&str>; 5]) -> Vec<BriefSection> {
        let revs = [
            "1765123456789.00003",
            ZERO,
            "1765120000000.00001",
            "1765120000000.00000",
            "1765121111111.00002",
        ];
        PersonaSection::ALL[1..]
            .iter()
            .zip(contents.iter().zip(revs))
            .map(|(&section, (c, rev))| BriefSection {
                section,
                rev: rev.to_owned(),
                content: c.map(str::to_owned),
            })
            .collect()
    }

    fn term(name: &str, aliases: &[&str], summary: Option<&str>) -> BriefTerm {
        BriefTerm {
            name: name.into(),
            aliases: aliases.iter().map(|a| a.to_string()).collect(),
            summary: summary.map(str::to_owned),
        }
    }

    fn empty() -> BriefOutput {
        BriefOutput {
            profile: None,
            self_node: None,
            sections: sections([None; 5]),
            terms: vec![],
            nodes: 0,
            docs: 0,
        }
    }

    fn chars(s: &str) -> usize {
        s.chars().count()
    }

    #[test]
    fn empty_brief_snapshot() {
        let want = "# brief · 0 nodes · 0 docs · 0 terms\n\
## profile (user-only)\n(empty)\n\
## identity · rev 1765123456789.00003\n(empty)\n\
## ideology_values · rev 0000000000000.00000\n(empty)\n\
## tastes_likes · rev 1765120000000.00001\n(empty)\n\
## dislikes_boundaries · rev 1765120000000.00000\n(empty)\n\
## communication_patterns · rev 1765121111111.00002\n(empty)\n\
## lexicon (0)\n(empty)\n";
        assert_eq!(brief_text(&empty()), want);
    }

    #[test]
    fn small_full_example_snapshot() {
        let out = BriefOutput {
            profile: Some("Lior, 34, lives in Valencia.".into()),
            self_node: Some(BriefSelf {
                handle: "n:7kq2m9".into(),
                name: "Lior Brandt".into(),
                summary: Some("Ceramics teacher.\nLoves walks.".into()),
            }),
            sections: sections([
                Some("Calm, curious."),
                None,
                Some("Likes tea."),
                Some("No diet advice."),
                Some("Short answers."),
            ]),
            terms: vec![
                term("Deep talk", &["diptongo", "dipto"], Some("A long chat.")),
                term("Sobremesa", &[], Some("Lingering at the table.")),
                term("Bare", &[], None),
            ],
            nodes: 220,
            docs: 503,
        };
        let want = "# brief · 220 nodes · 503 docs · 3 terms\n\
## profile (user-only)\nLior, 34, lives in Valencia.\n\
## self\nn:7kq2m9 Lior Brandt: Ceramics teacher. Loves walks.\n\
## identity · rev 1765123456789.00003\nCalm, curious.\n\
## ideology_values · rev 0000000000000.00000\n(empty)\n\
## tastes_likes · rev 1765120000000.00001\nLikes tea.\n\
## dislikes_boundaries · rev 1765120000000.00000\nNo diet advice.\n\
## communication_patterns · rev 1765121111111.00002\nShort answers.\n\
## lexicon (3)\n\
\"diptongo\", \"dipto\" → Deep talk: A long chat.\n\
Sobremesa: Lingering at the table.\n\
Bare\n";
        assert_eq!(brief_text(&out), want);
    }

    fn omitted_keys(text: &str) -> Vec<String> {
        text.lines()
            .filter(|l| l.contains(" · omitted, "))
            .map(|l| {
                l.split(" · ")
                    .next()
                    .unwrap()
                    .trim_start_matches("## ")
                    .to_owned()
            })
            .collect()
    }

    fn sized(profile: usize, sect: [usize; 5]) -> BriefOutput {
        let mut out = empty();
        out.profile = Some("p".repeat(profile)).filter(|p| !p.is_empty());
        for (s, n) in out.sections.iter_mut().zip(sect) {
            s.content = Some("x".repeat(n)).filter(|c| !c.is_empty());
        }
        out
    }

    #[test]
    fn cuts_follow_cut_order_and_keep_display_order() {
        let one = brief_text(&sized(100, [4_000; 5]));
        assert_eq!(omitted_keys(&one), ["tastes_likes"]);
        assert!(one.contains("## tastes_likes · omitted, 4000 chars → read(\"p:tastes_likes\")\n"));
        assert!(!one.contains("## tastes_likes · rev"));

        let three = brief_text(&sized(8_000, [4_000; 5]));
        assert_eq!(
            omitted_keys(&three),
            ["identity", "ideology_values", "tastes_likes"]
        );
        let at = |k: &str| three.find(&format!("## {k}")).unwrap();
        assert!(
            at("identity") < at("ideology_values") && at("ideology_values") < at("tastes_likes")
        );
        assert!(three.contains("## dislikes_boundaries · rev "));

        let all = brief_text(&sized(30_000, [3_000; 5]));
        assert_eq!(
            omitted_keys(&all),
            [
                "profile (user-only)",
                "identity",
                "ideology_values",
                "tastes_likes",
                "dislikes_boundaries",
                "communication_patterns"
            ]
        );
        assert!(
            all.contains("## profile (user-only) · omitted, 30000 chars → read(\"p:profile\")\n")
        );
        assert!(!all.contains(" · rev 1765"));
    }

    #[test]
    fn empty_sections_are_never_reported_omitted() {
        let mut out = sized(0, [0, 0, 0, 0, 0]);
        out.terms = (0..60)
            .map(|i| term(&format!("T{i:03}"), &[], Some(&"s".repeat(400))))
            .collect();
        let text = brief_text(&out);
        assert!(omitted_keys(&text).is_empty());
        assert!(text.contains("not shown (over 20k)"));
    }

    #[test]
    fn lexicon_tail_drops_last_terms_with_matching_footer() {
        let mut out = sized(10, [2_000; 5]);
        out.terms = (0..80)
            .map(|i| term(&format!("T{i:03}"), &["al"], Some(&"s".repeat(400))))
            .collect();
        let text = brief_text(&out);
        assert!(chars(&text) <= BRIEF_CAP);
        assert!(text.starts_with("# brief · 0 nodes · 0 docs · 80 terms\n"));
        assert_eq!(omitted_keys(&text).len(), 6);
        let shown = text.lines().filter(|l| l.starts_with("\"al\" → T")).count();
        assert!(shown > 0 && shown < 80);
        for i in 0..shown {
            assert!(text.contains(&format!("→ T{i:03}: ")));
        }
        assert!(text.ends_with(&format!(
            "+{} terms not shown (over 20k) → recall(\"<expression>\")\n",
            80 - shown
        )));
    }

    #[test]
    fn cap_counts_chars_not_bytes() {
        let mut out = empty();
        out.sections[0].content = Some("é".repeat(1_450));
        out.terms = (0..45)
            .map(|i| term(&format!("Ñ{i:02}"), &["ü"], Some(&"ñ".repeat(390))))
            .collect();
        let text = brief_text(&out);
        assert!(
            chars(&text) > 19_000 && chars(&text) <= BRIEF_CAP,
            "{}",
            chars(&text)
        );
        assert!(text.len() > BRIEF_CAP);
        assert!(omitted_keys(&text).is_empty());
        assert!(!text.contains("not shown"));
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn upto(&mut self, max: usize) -> usize {
            (self.next() % (max as u64 + 1)) as usize
        }

        fn text(&mut self, max: usize) -> String {
            const PIECES: [&str; 6] = ["abc ", "ñ", "é", "😀", "\n", "xyz"];
            let n = self.upto(max);
            let mut out = String::new();
            while out.chars().count() < n {
                out.push_str(PIECES[self.upto(5)]);
            }
            out.chars().take(n).collect()
        }
    }

    fn random_brief(r: &mut Rng, case: usize) -> BriefOutput {
        let mut out = empty();
        out.profile = Some(r.text(30_000)).filter(|p| !p.is_empty());
        for s in &mut out.sections {
            s.content = Some(r.text(3_000)).filter(|c| !c.is_empty());
        }
        if r.upto(1) == 1 {
            out.self_node = Some(BriefSelf {
                handle: "n:abc123".into(),
                name: r.text(300),
                summary: Some(r.text(5_000)),
            });
        }
        let count = r.upto(if case.is_multiple_of(40) { 1_500 } else { 150 });
        out.terms = (0..count)
            .map(|i| BriefTerm {
                name: format!("T{i:04}{}", r.text(10)),
                aliases: (0..r.upto(20)).map(|_| r.text(12)).collect(),
                summary: Some(r.text(2_000)).filter(|s| !s.is_empty()),
            })
            .collect();
        out
    }

    #[test]
    fn property_cap_and_invariants() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for case in 0..300 {
            let out = random_brief(&mut r, case);
            let text = brief_text(&out);
            assert!(chars(&text) <= BRIEF_CAP, "case {case}: {}", chars(&text));

            let uncut: String = slots(&out)
                .iter()
                .map(|s| s.text.clone())
                .chain(out.terms.iter().map(term_line))
                .collect();
            if chars(&uncut) <= BRIEF_CAP {
                assert_eq!(text, uncut, "case {case}");
            }

            for sec in out.sections.iter().filter(|s| s.content.is_some()) {
                let key = sec.section.as_str();
                let full = format!(
                    "## {key} · rev {}\n{}\n",
                    sec.rev,
                    sec.content.as_ref().unwrap()
                );
                let omitted = format!("## {key} · omitted, ");
                assert!(
                    text.contains(&full) ^ text.contains(&omitted),
                    "case {case} {key}"
                );
            }

            let lex = text.find("## lexicon (").unwrap();
            let tail: Vec<&str> = text[lex..].split_inclusive('\n').skip(1).collect();
            let shown: Vec<&str> = tail
                .iter()
                .copied()
                .filter(|l| !l.starts_with('+') && *l != "(empty)\n")
                .collect();
            assert!(shown.len() <= out.terms.len());
            for (line, t) in shown.iter().zip(&out.terms) {
                assert_eq!(*line, term_line(t), "case {case}");
            }
            if shown.len() < out.terms.len() {
                assert!(
                    text.ends_with(&footer(out.terms.len() - shown.len())),
                    "case {case}"
                );
                let keys = out.sections.iter().filter(|s| s.content.is_some());
                assert!(
                    keys.count() == omitted_keys(&text).len() - usize::from(out.profile.is_some())
                );
                let empties = out.sections.iter().filter(|s| s.content.is_none()).count();
                assert_eq!(text.matches(" · rev ").count(), empties, "case {case}");
            }
        }
    }
}
