use crate::domain::{NodeType, fold};
use crate::recall::embedding::{MAX_TOKENS, PASSAGE_PREFIX, QUERY_PREFIX};
use crate::recall::model::E5_SMALL_INT8;

pub const CHUNK_CHARS: usize = 1_200;
pub const CHUNK_OVERLAP: usize = 200;
pub const CHUNK_MIN: usize = 600;
pub const WORD_SNAP: usize = 40;
pub const NODE_TEXT_V: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub start: u32,
    pub end: u32,
}

fn cut_point(chars: &[char], start: usize) -> usize {
    let range = start + CHUNK_MIN..=start + CHUNK_CHARS;
    let rule = |hit: &dyn Fn(usize) -> bool| range.clone().rev().find(|&p| hit(p));
    rule(&|p| chars[p - 2] == '\n' && chars[p - 1] == '\n')
        .or_else(|| {
            rule(&|p| matches!(chars[p - 1], '.' | '!' | '?' | '…') && chars[p].is_whitespace())
        })
        .or_else(|| rule(&|p| chars[p].is_whitespace()))
        .unwrap_or(start + CHUNK_CHARS)
}

pub fn chunk_document(text: &str) -> Vec<Chunk> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let mut start = 0;
    loop {
        if n - start <= CHUNK_CHARS {
            out.push(Chunk {
                start: start as u32,
                end: n as u32,
            });
            return out;
        }
        let p = cut_point(&chars, start);
        out.push(Chunk {
            start: start as u32,
            end: p as u32,
        });
        let next = p - CHUNK_OVERLAP;
        start = (next + 1..=next + WORD_SNAP)
            .find(|&q| chars[q - 1].is_whitespace())
            .unwrap_or(next);
    }
}

pub fn char_slice(text: &str, c: Chunk) -> &str {
    let byte = |i: u32| {
        text.char_indices()
            .nth(i as usize)
            .map_or(text.len(), |(b, _)| b)
    };
    let from = byte(c.start);
    &text[from..byte(c.end).max(from)]
}

pub fn node_text(
    node_type: NodeType,
    name: &str,
    aliases: &[String],
    summary: Option<&str>,
) -> String {
    let name_fold = fold(name);
    let mut keyed: Vec<(String, &str)> = aliases
        .iter()
        .map(|a| (fold(a), a.as_str()))
        .filter(|(f, _)| *f != name_fold)
        .collect();
    keyed.sort();
    keyed.dedup_by(|a, b| a.0 == b.0);
    let mut text = format!("{name} ({})", node_type.as_str());
    if !keyed.is_empty() {
        let names: Vec<&str> = keyed.iter().map(|(_, a)| *a).collect();
        text.push_str(&format!("; aka {}", names.join(", ")));
    }
    if let Some(s) = summary {
        text.push_str(&format!(". {s}"));
    }
    text
}

pub fn index_version() -> String {
    format!(
        "me5s-int8:{}:{}|q={:?}|p={:?}|tok={}|chunk={}/{}/{}|node=v{}",
        &E5_SMALL_INT8.model.sha256[..16],
        &E5_SMALL_INT8.tokenizer.sha256[..16],
        QUERY_PREFIX,
        PASSAGE_PREFIX,
        MAX_TOKENS,
        CHUNK_CHARS,
        CHUNK_OVERLAP,
        CHUNK_MIN,
        NODE_TEXT_V
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lens(text: &str) -> Vec<(u32, u32)> {
        chunk_document(text)
            .iter()
            .map(|c| (c.start, c.end))
            .collect()
    }

    #[test]
    fn short_text_is_one_chunk() {
        let t = "a".repeat(1_200);
        assert_eq!(lens(&t), vec![(0, 1_200)]);
        assert_eq!(lens("hola"), vec![(0, 4)]);
        assert!(chunk_document("").is_empty());
    }

    #[test]
    fn cuts_after_paragraph_before_sentence() {
        let mut t = "word ".repeat(178);
        t.push_str("\n\n");
        t.push_str(&"word ".repeat(40));
        t.push_str("End. ");
        t.push_str(&"word ".repeat(100));
        let c = chunk_document(&t);
        assert_eq!(c[0].end, 892);
        assert_eq!(&t[890..892], "\n\n");
    }

    #[test]
    fn cuts_after_sentence_without_paragraph() {
        let mut t = "word ".repeat(200);
        t.push_str("Done. ");
        t.push_str(&"word ".repeat(100));
        let c = chunk_document(&t);
        assert_eq!(c[0].end, 1_005);
        assert!(t[..1_005].ends_with("Done."));
    }

    #[test]
    fn hard_cut_overlaps_exactly_200() {
        let t = "x".repeat(3_000);
        assert_eq!(lens(&t), vec![(0, 1_200), (1_000, 2_200), (2_000, 3_000)]);
    }

    #[test]
    fn multibyte_offsets_are_chars() {
        let t = "añé😀 ".repeat(700);
        let n = t.chars().count() as u32;
        let chunks = chunk_document(&t);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.last().map(|c| c.end), Some(n));
        for c in chunks {
            let want: String = t
                .chars()
                .skip(c.start as usize)
                .take((c.end - c.start) as usize)
                .collect();
            assert_eq!(char_slice(&t, c), want);
        }
        let past = Chunk {
            start: n,
            end: n + 5,
        };
        assert_eq!(char_slice(&t, past), "");
    }

    fn generated(seed: usize, size: usize) -> String {
        let pieces = [
            "alpha ",
            "beta gamma ",
            "Sentence end. ",
            "\n\n",
            "ñandú ",
            "x",
        ];
        let mut out = String::new();
        let mut i = seed;
        while out.chars().count() < size {
            i = (i * 31 + 7) % 1_000;
            out.push_str(pieces[i % pieces.len()]);
        }
        out.chars().take(size).collect()
    }

    #[test]
    fn invariants_hold_over_generated_texts() {
        for (k, size) in [1, 599, 1_200, 1_201, 1_800, 2_400, 5_000, 12_345, 20_000]
            .into_iter()
            .enumerate()
        {
            for seed in 0..6 {
                let t = generated(seed + k, size);
                let n = t.chars().count() as u32;
                let c = chunk_document(&t);
                assert_eq!(c[0].start, 0);
                assert_eq!(c.last().map(|x| x.end), Some(n));
                for w in c.windows(2) {
                    assert!(w[1].start > w[0].start);
                    let overlap = w[0].end - w[1].start;
                    assert!((160..=200).contains(&overlap), "overlap {overlap}");
                    assert!(w[0].end - w[0].start >= CHUNK_MIN as u32);
                }
                for x in &c {
                    let len = (x.end - x.start) as usize;
                    assert!(len > 0 && len <= CHUNK_CHARS);
                }
            }
        }
    }

    fn aliases(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn node_text_forms() {
        assert_eq!(
            node_text(NodeType::Emotion, "Anxiety", &[], None),
            "Anxiety (Emotion)"
        );
        assert_eq!(
            node_text(
                NodeType::Emotion,
                "Anxiety",
                &aliases(&["nervios", "ansiedad", "nervios", "ANXIETY"]),
                Some("Recurring worry before exams.")
            ),
            "Anxiety (Emotion); aka ansiedad, nervios. Recurring worry before exams."
        );
        assert_eq!(
            node_text(NodeType::Place, "Madrid", &[], Some("Capital city.")),
            "Madrid (Place). Capital city."
        );
    }

    #[test]
    fn node_text_ignores_alias_order() {
        let a = node_text(NodeType::Theme, "Pottery", &aliases(&["b", "a", "c"]), None);
        let b = node_text(NodeType::Theme, "Pottery", &aliases(&["c", "a", "b"]), None);
        assert_eq!(a, b);
    }

    #[test]
    fn index_version_pins_every_input() {
        let v = index_version();
        assert!(v.contains(&E5_SMALL_INT8.model.sha256[..16]));
        assert!(v.contains(&E5_SMALL_INT8.tokenizer.sha256[..16]));
        for part in [
            "q=\"query: \"",
            "p=\"passage: \"",
            "tok=512",
            "chunk=1200/200/600",
            "node=v1",
        ] {
            assert!(v.contains(part), "{v} missing {part}");
        }
    }
}
