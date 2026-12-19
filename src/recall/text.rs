use std::collections::{HashMap, HashSet};

use crate::domain::fold;

pub const MAX_TERMS: usize = 32;
const MIN_TERM_CHARS: usize = 2;
const SNAP_WINDOW: usize = 40;

pub fn query_terms(query: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    fold(query)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= MIN_TERM_CHARS)
        .filter(|t| seen.insert(*t))
        .take(MAX_TERMS)
        .map(str::to_owned)
        .collect()
}

pub fn word_spans(text: &str) -> Vec<(usize, usize, String)> {
    let mut spans = Vec::new();
    let mut start: Option<(usize, usize)> = None;
    let mut chars = 0;
    for (byte, c) in text.char_indices() {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some((chars, byte)),
            (false, Some((cs, bs))) => {
                spans.push((cs, chars, fold(&text[bs..byte])));
                start = None;
            }
            _ => {}
        }
        chars += 1;
    }
    if let Some((cs, bs)) = start {
        spans.push((cs, chars, fold(&text[bs..])));
    }
    spans
}

pub fn best_anchor(text: &str, terms: &[String], window: usize) -> u32 {
    let wanted: HashSet<&str> = terms.iter().map(String::as_str).collect();
    let spans = word_spans(text);
    let hits: Vec<(usize, usize, &str)> = spans
        .iter()
        .filter(|(_, _, w)| wanted.contains(w.as_str()))
        .map(|(s, e, w)| (*s, *e, w.as_str()))
        .collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut best: Option<(usize, usize, usize, usize)> = None;
    let mut left = 0;
    for right in 0..hits.len() {
        *counts.entry(hits[right].2).or_insert(0) += 1;
        while hits[right].1 - hits[left].0 > window && left < right {
            if let Some(n) = counts.get_mut(hits[left].2) {
                *n -= 1;
                if *n == 0 {
                    counts.remove(hits[left].2);
                }
            }
            left += 1;
        }
        let score = (counts.len(), right - left + 1);
        if best.is_none_or(|(d, n, _, _)| score > (d, n)) {
            best = Some((score.0, score.1, left, right));
        }
    }
    best.map_or(0, |(_, _, l, r)| ((hits[l].0 + hits[r].1) / 2) as u32)
}

pub fn window(chars: &[char], anchor: usize, w: usize) -> (usize, usize) {
    let total = chars.len();
    let start = anchor.saturating_sub(w / 2).min(total - w);
    let end = start + w;
    let mut s = start;
    if s > 0 {
        let stop = (s + SNAP_WINDOW).min(end);
        if let Some(p) = chars[s..stop].iter().position(|c| c.is_whitespace()) {
            s += p + 1;
        }
    }
    let mut e = end;
    if e < total {
        let from = e.saturating_sub(SNAP_WINDOW).max(s);
        if let Some(p) = chars[from..e].iter().rposition(|c| c.is_whitespace()) {
            e = from + p;
        }
    }
    if e > s { (s, e) } else { (start, end) }
}

pub fn excerpt(text: &str, anchor: u32, width: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let total = chars.len();
    if total <= width {
        return text.to_owned();
    }
    let (a, b) = window(&chars, anchor as usize, width);
    let lead = if a > 0 { "…" } else { "" };
    let trail = if b < total { "…" } else { "" };
    format!("{lead}{}{trail}", chars[a..b].iter().collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_tokenize_and_strip_operators() {
        assert_eq!(
            query_terms("Ana's  NEAR(x) col:Ánxiety* a"),
            ["ana", "near", "col", "anxiety"]
        );
    }

    #[test]
    fn terms_dedup_keeps_first_seen() {
        assert_eq!(query_terms("beta alpha BETA alpha"), ["beta", "alpha"]);
    }

    #[test]
    fn terms_capped_at_32() {
        let q: Vec<String> = (0..33).map(|i| format!("w{i:02}")).collect();
        let terms = query_terms(&q.join(" "));
        assert_eq!(terms.len(), MAX_TERMS);
        assert_eq!(terms[31], "w31");
    }

    #[test]
    fn terms_empty_and_hostile_queries() {
        assert!(query_terms("").is_empty());
        assert!(query_terms("   ").is_empty());
        assert!(query_terms("\"*()^:-_' a").is_empty());
        assert_eq!(query_terms("\"x\" OR \"y\" AND z*"), ["or", "and"]);
    }

    #[test]
    fn spans_use_char_offsets_not_bytes() {
        let spans = word_spans("é 😀 ﬁancé, ok");
        assert_eq!(
            spans,
            vec![
                (0, 1, "e".to_owned()),
                (4, 9, "fiance".to_owned()),
                (11, 13, "ok".to_owned()),
            ]
        );
    }

    #[test]
    fn anchor_picks_denser_cluster() {
        let filler = "lorem ".repeat(1500);
        let text = format!("pottery {filler}pottery clay glaze kiln {filler}");
        let terms = ["pottery", "clay", "glaze", "kiln"].map(String::from);
        let anchor = best_anchor(&text, &terms, 40) as usize;
        let dense = 8 + filler.len();
        assert!((dense..dense + 30).contains(&anchor), "anchor {anchor}");
    }

    #[test]
    fn anchor_prefers_distinct_terms_then_earliest() {
        let terms = ["aa", "bb"].map(String::from);
        let text = "aa aa aa aa ........ aa bb";
        let anchor = best_anchor(text, &terms, 6) as usize;
        assert!(anchor >= 21, "distinct window wins, got {anchor}");
        assert_eq!(best_anchor("aa x aa", &["aa".to_owned()], 3), 1);
    }

    #[test]
    fn anchor_without_hits_is_zero() {
        assert_eq!(best_anchor("nothing here", &["zz".to_owned()], 20), 0);
        assert_eq!(best_anchor("", &["zz".to_owned()], 20), 0);
        assert_eq!(best_anchor("aa", &[], 20), 0);
    }

    #[test]
    fn excerpt_short_text_whole() {
        assert_eq!(excerpt("short text", 3, 320), "short text");
    }

    #[test]
    fn excerpt_window_has_ellipses_and_width() {
        let text = "lorem ipsum ".repeat(100);
        let out = excerpt(&text, 600, 100);
        assert!(out.starts_with('…') && out.ends_with('…'));
        assert!(out.chars().count() <= 102);
        let head = excerpt(&text, 0, 100);
        assert!(!head.starts_with('…') && head.ends_with('…'));
    }
}
