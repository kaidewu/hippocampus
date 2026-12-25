use std::time::Instant;

use super::library::{LibraryService, log, page, window};
use super::memory::ServiceError;
use crate::domain::HandleKind;
use crate::schemas::library::{ListPage, node_cursor};
use crate::schemas::search::SearchNode;
use crate::storage::{NodeSort, PageAt};

impl LibraryService {
    pub async fn dictionary(
        &self,
        folded: Option<&str>,
        at: PageAt,
    ) -> Result<ListPage<SearchNode>, ServiceError> {
        let started = Instant::now();
        let storage = &self.storage;
        let w = window(&at, move |at, n| async move {
            storage.list_dictionary(folded, &at, n).await
        })
        .await?;
        let keys: Vec<String> = w
            .rows
            .iter()
            .map(|r| r.entry.node.handle_key.clone())
            .collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Node, &keys)
            .await?;
        let items = w
            .rows
            .iter()
            .zip(handles)
            .map(|(r, handle)| SearchNode {
                handle,
                name: r.entry.node.name.clone(),
                node_type: r.entry.node.node_type,
                aliases: r.aliases.clone(),
                summary: r.entry.summary.clone(),
            })
            .collect();
        log(
            "dictionary",
            w.rows.len(),
            usize::from(folded.is_some()),
            &at,
            started,
        );
        Ok(page(w, items, |r| node_cursor(NodeSort::Name, &r.entry)))
    }
}
