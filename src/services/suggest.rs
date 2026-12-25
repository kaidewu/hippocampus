use std::time::Instant;

use super::library::LibraryService;
use super::memory::ServiceError;
use crate::domain::HandleKind;
use crate::schemas::{SuggestResponse, SuggestedPage};

const SUGGEST_LIMIT: u32 = 8;

impl LibraryService {
    pub async fn suggest(&self, folded: &str) -> Result<SuggestResponse, ServiceError> {
        let started = Instant::now();
        let rows = self.storage.suggest_nodes(folded, SUGGEST_LIMIT).await?;
        let keys: Vec<String> = rows.iter().map(|r| r.node.handle_key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Node, &keys)
            .await?;
        let pages: Vec<SuggestedPage> = rows
            .into_iter()
            .zip(handles)
            .map(|(r, handle)| SuggestedPage {
                handle,
                name: r.node.name,
                node_type: r.node.node_type,
                alias: r.alias,
            })
            .collect();
        tracing::debug!(
            rows = pages.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "suggest"
        );
        Ok(SuggestResponse { pages })
    }
}
