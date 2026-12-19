use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

pub fn fold(s: &str) -> String {
    let stripped: String = s
        .to_lowercase()
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn spec_cases() {
        assert_eq!(fold("  Ánxiety   Muñoz "), "anxiety munoz");
        assert_eq!(fold("İstanbul"), "istanbul");
        assert_eq!(fold("ﬁancé"), "fiance");
        assert_eq!(fold("Ｆｕｌｌ"), "full");
    }

    #[test]
    fn keeps_punctuation_and_collapses_unicode_space() {
        assert_eq!(fold("St.\u{a0}John\u{2003}Jr."), "st. john jr.");
    }
}
