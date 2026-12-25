use std::time::Instant;

use uuid::Uuid;

use super::detail::key_of;
use super::library::{LibraryService, log, page, window};
use super::memory::ServiceError;
use super::read::{first_line, resolve_node};
use crate::domain::HandleKind;
use crate::schemas::EntityRef;
use crate::schemas::library::ListPage;
use crate::schemas::timeline::{
    PeriodCount, TimelineChoices, TimelineMemory, TimelinePeriods, timeline_cursor,
};
use crate::storage::PageAt;

impl LibraryService {
    /// Resolves the handles, following merges, into distinct page ids.
    async fn scope(&self, given: &[String]) -> Result<Vec<Uuid>, ServiceError> {
        let mut ids = Vec::new();
        for handle in given {
            let key = key_of(handle, HandleKind::Node)?;
            ids.push(resolve_node(self.storage.as_ref(), handle, &key).await?.id);
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }

    pub async fn timeline_periods(
        &self,
        year: Option<&str>,
        scope: &[String],
    ) -> Result<TimelinePeriods, ServiceError> {
        let started = Instant::now();
        let nodes = self.scope(scope).await?;
        let mut rows = self.storage.timeline_periods(year, &nodes).await?;
        rows.sort_by(|a, b| {
            (a.period == "undated")
                .cmp(&(b.period == "undated"))
                .then_with(|| b.period.cmp(&a.period))
        });
        log(
            "timeline_periods",
            rows.len(),
            nodes.len(),
            &PageAt::First,
            started,
        );
        Ok(TimelinePeriods {
            periods: rows
                .into_iter()
                .map(|r| PeriodCount {
                    period: r.period,
                    total: r.total,
                })
                .collect(),
        })
    }

    pub async fn timeline_memories(
        &self,
        period: &str,
        scope: &[String],
        at: PageAt,
    ) -> Result<ListPage<TimelineMemory>, ServiceError> {
        let started = Instant::now();
        let nodes = self.scope(scope).await?;
        let (storage, ids) = (&self.storage, nodes.as_slice());
        let w = window(&at, move |at, n| async move {
            storage.timeline_memories(period, ids, &at, n).await
        })
        .await?;
        let keys: Vec<String> = w.rows.iter().map(|r| r.handle_key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Document, &keys)
            .await?;
        let items = w
            .rows
            .iter()
            .zip(handles)
            .map(|(r, handle)| TimelineMemory {
                handle,
                occurred_at: r.occurred_at.clone(),
                saved_at: r.created_at,
                kind: r.kind,
                author: r.author,
                client: r.client.clone(),
                lang: r.lang.as_str().to_owned(),
                preview: first_line(&r.head),
            })
            .collect();
        log("timeline_memories", w.rows.len(), nodes.len(), &at, started);
        Ok(page(w, items, |r| timeline_cursor(period, r)))
    }

    pub async fn timeline_choices(
        &self,
        node: Option<String>,
    ) -> Result<TimelineChoices, ServiceError> {
        let started = Instant::now();
        let node = self.scope(node.as_slice()).await?.pop();
        let rows = self.storage.timeline_choices(node).await?;
        let keys: Vec<String> = rows.iter().map(|r| r.handle_key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Node, &keys)
            .await?;
        let pages: Vec<EntityRef> = rows
            .into_iter()
            .zip(handles)
            .map(|(r, handle)| EntityRef {
                handle,
                name: r.name,
                node_type: r.node_type,
            })
            .collect();
        log(
            "timeline_choices",
            pages.len(),
            usize::from(node.is_some()),
            &PageAt::First,
            started,
        );
        Ok(TimelineChoices { pages })
    }
}
