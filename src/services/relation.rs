use std::time::Instant;

use super::library::{LibraryService, log};
use super::memory::ServiceError;
use super::read::{invalid, resolve_node};
use crate::domain::{EdgeType, ErrorCode, HandleKind, Issue, edge_id, parse_handle};
use crate::schemas::{EntityRef, RelationDetail, RelationSource, SourceExcerpt};
use crate::storage::{NodeRef, PageAt, StorageError};

const EXCERPT_CHARS: usize = 600;

fn excerpt(text: &str) -> (String, bool) {
    match text.char_indices().nth(EXCERPT_CHARS) {
        Some((end, _)) => (text[..end].to_owned(), true),
        None => (text.to_owned(), false),
    }
}

fn node_key(given: &str) -> Result<String, ServiceError> {
    parse_handle(given)
        .map(|(_, key)| key)
        .map_err(|issue| invalid("handle", issue))
}

fn entity(node: NodeRef, handle: String) -> EntityRef {
    EntityRef {
        handle,
        name: node.name,
        node_type: node.node_type,
    }
}

impl LibraryService {
    /// `from` and `to` are bare node keys, in the stored direction of the relationship.
    pub async fn relation(
        &self,
        from: &str,
        edge_type: &str,
        to: &str,
    ) -> Result<RelationDetail, ServiceError> {
        let started = Instant::now();
        let edge_type = EdgeType::new(edge_type).map_err(|issue| invalid("type", issue))?;
        let (given_from, given_to) = (format!("n:{from}"), format!("n:{to}"));
        let (from_key, to_key) = (node_key(&given_from)?, node_key(&given_to)?);
        let storage = self.storage.as_ref();
        let from = resolve_node(storage, &given_from, &from_key).await?;
        let to = resolve_node(storage, &given_to, &to_key).await?;
        let row = storage
            .relation(edge_id(&from.id, &to.id, &edge_type))
            .await?
            .ok_or_else(|| {
                invalid(
                    "type",
                    Issue::new(ErrorCode::UnknownHandle, "no such relationship"),
                )
            })?;
        let source = match row.source {
            Some(doc) => {
                let handle = storage
                    .shortest_handles(
                        HandleKind::Document,
                        std::slice::from_ref(&doc.doc.handle_key),
                    )
                    .await?
                    .pop()
                    .ok_or(StorageError::Corrupt("missing handle"))?;
                let (excerpt, truncated) = excerpt(&doc.text);
                RelationSource::Recorded(SourceExcerpt {
                    handle,
                    kind: doc.doc.kind,
                    lang: doc.lang.as_str().to_owned(),
                    author: doc.author,
                    client: doc.client,
                    occurred_at: doc.occurred_at,
                    saved_at: doc.created_at,
                    excerpt,
                    truncated,
                })
            }
            None if row.had_source => RelationSource::Forgotten,
            None => RelationSource::None,
        };
        let keys = [from.handle_key.clone(), to.handle_key.clone()];
        let handles = storage.shortest_handles(HandleKind::Node, &keys).await?;
        let Ok([from_handle, to_handle]) = <[String; 2]>::try_from(handles) else {
            return Err(StorageError::Corrupt("missing handle").into());
        };
        log("relation", 1, 0, &PageAt::First, started);
        Ok(RelationDetail {
            from: entity(from, from_handle),
            to: entity(to, to_handle),
            edge_type: edge_type.as_str().to_owned(),
            note: row.note,
            recorded_at: row.recorded_at,
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_cuts_on_characters() {
        let mixed = "é🌿".repeat(300);
        assert_eq!(excerpt(&mixed), (mixed.clone(), false));
        assert_eq!(excerpt(&format!("{mixed}é")), (mixed, true));
        let emoji = "🌿".repeat(601);
        assert_eq!(excerpt(&emoji), ("🌿".repeat(600), true));
        assert_eq!(excerpt(" short\n"), (" short\n".to_owned(), false));
    }
}
