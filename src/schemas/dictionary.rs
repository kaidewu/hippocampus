use serde::Deserialize;

use super::FieldError;
use super::library::{NodeListParams, NodeSortName};
use super::suggest::SuggestParams;
use crate::storage::PageAt;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DictionaryParams {
    pub q: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
}

impl DictionaryParams {
    pub fn check(self) -> Result<(Option<String>, PageAt), FieldError> {
        let folded = self.q.map(|q| SuggestParams { q }.check()).transpose()?;
        let cursor = NodeListParams {
            node_type: None,
            sort: Some(NodeSortName::Name),
            after: self.after,
            before: self.before,
        };
        let (_, _, at) = cursor.check()?;
        Ok((folded, at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_q_browses_and_blank_q_is_rejected() {
        let check = |q: Option<&str>| {
            DictionaryParams {
                q: q.map(str::to_owned),
                after: None,
                before: None,
            }
            .check()
        };
        assert_eq!(check(None).unwrap(), (None, PageAt::First));
        assert_eq!(check(Some(" Ála ")).unwrap().0.as_deref(), Some("ala"));
        assert!(check(Some("")).is_err());
    }
}
