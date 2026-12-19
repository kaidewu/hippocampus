use crate::domain::{Author, NodeType};
use crate::recall::index::IndexDoc;
use crate::storage::NodeRef;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchFilter {
    pub node_type: Option<NodeType>,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub lang: Option<String>,
    pub author: Option<Author>,
    pub client: Option<String>,
}

impl SearchFilter {
    pub fn filters_nodes(&self) -> bool {
        self.node_type.is_some()
    }

    pub fn filters_docs(&self) -> bool {
        self.from_ms.is_some()
            || self.to_ms.is_some()
            || self.lang.is_some()
            || self.author.is_some()
            || self.client.is_some()
    }

    pub fn node_ok(&self, n: &NodeRef) -> bool {
        self.node_type.is_none_or(|t| t == n.node_type)
    }

    pub fn doc_ok(&self, d: &IndexDoc) -> bool {
        self.from_ms.is_none_or(|from| d.span.1 > from)
            && self.to_ms.is_none_or(|to| d.span.0 < to)
            && self.lang.as_ref().is_none_or(|l| *l == d.lang)
            && self.author.is_none_or(|a| a == d.author)
            && self.client.as_ref().is_none_or(|c| *c == d.client)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recall::index::testkit::Fx;
    use chrono::NaiveDate;

    fn ms(date: &str) -> i64 {
        date.parse::<NaiveDate>()
            .unwrap()
            .and_time(chrono::NaiveTime::MIN)
            .and_utc()
            .timestamp_millis()
    }

    fn range(from: Option<&str>, to_inclusive: Option<&str>) -> SearchFilter {
        SearchFilter {
            from_ms: from.map(ms),
            to_ms: to_inclusive.map(|t| ms(t) + 86_400_000),
            ..Default::default()
        }
    }

    fn doc_at(occurred_at: &str) -> IndexDoc {
        let mut fx = Fx::default();
        fx.doc(Some(occurred_at), 0);
        fx.build().docs.remove(0)
    }

    #[test]
    fn default_is_inactive_and_passes_all() {
        let f = SearchFilter::default();
        assert!(!f.filters_nodes() && !f.filters_docs());
        assert!(f.doc_ok(&doc_at("2026-01-01")));
    }

    #[test]
    fn doc_ok_each_facet() {
        let mut fx = Fx::default();
        let id = fx.doc(None, 0);
        fx.doc_meta(id, Author::Agent, "cli-a", "es");
        let d = fx.build().docs.remove(0);
        let ok = |f: SearchFilter| f.doc_ok(&d);
        assert!(ok(SearchFilter {
            author: Some(Author::Agent),
            ..Default::default()
        }));
        assert!(!ok(SearchFilter {
            author: Some(Author::User),
            ..Default::default()
        }));
        assert!(ok(SearchFilter {
            client: Some("cli-a".into()),
            ..Default::default()
        }));
        assert!(!ok(SearchFilter {
            client: Some("CLI-A".into()),
            ..Default::default()
        }));
        assert!(ok(SearchFilter {
            lang: Some("es".into()),
            ..Default::default()
        }));
        assert!(!ok(SearchFilter {
            lang: Some("en".into()),
            ..Default::default()
        }));
    }

    #[test]
    fn date_overlap_boundaries() {
        assert!(range(Some("2026-08-01"), None).doc_ok(&doc_at("2026")));
        assert!(!range(None, Some("2026-08-31")).doc_ok(&doc_at("2026-09")));
        let day = doc_at("2026-03-14");
        assert!(range(Some("2026-03-14"), Some("2026-03-14")).doc_ok(&day));
        assert!(!range(Some("2026-03-15"), None).doc_ok(&day));
        assert!(!range(None, Some("2026-03-13")).doc_ok(&day));
    }

    #[test]
    fn node_ok_type() {
        let mut fx = Fx::default();
        fx.person("pat");
        let ix = fx.build();
        let f = |t| SearchFilter {
            node_type: Some(t),
            ..Default::default()
        };
        assert!(f(NodeType::Person).node_ok(&ix.nodes[0]));
        assert!(!f(NodeType::Place).node_ok(&ix.nodes[0]));
        assert!(f(NodeType::Person).filters_nodes());
    }
}
