use std::sync::Arc;
use std::time::Instant;

use uuid::Uuid;

use super::memory::ServiceError;
use super::read::{first_line, invalid};
use crate::domain::turns;
use crate::domain::{ErrorCode, HandleKind, Issue};
use crate::schemas::library::{
    ConversationDetail, ConversationItem, LibraryDoc, LibraryNode, ListPage, conversation_cursor,
    doc_cursor, node_cursor,
};
use crate::storage::{
    ConversationRow, DateSort, DocListFilter, ListRows, NodeListFilter, NodeSort, PageAt, Storage,
    StorageError,
};

const LIST_PAGE: u32 = 50;
const SUMMARY_CLIP: usize = 160;

pub(super) struct Window<R> {
    pub(super) rows: Vec<R>,
    total: u64,
    prev: bool,
    next: bool,
}

pub(super) async fn window<R, Fut>(
    at: &PageAt,
    fetch: impl Fn(PageAt, u32) -> Fut,
) -> Result<Window<R>, StorageError>
where
    Fut: Future<Output = Result<ListRows<R>, StorageError>>,
{
    let mut list = fetch(at.clone(), LIST_PAGE + 1).await?;
    let more = list.rows.len() > LIST_PAGE as usize;
    list.rows.truncate(LIST_PAGE as usize);
    let (mut rows, total) = (list.rows, list.total);
    match at {
        PageAt::First => Ok(Window {
            prev: false,
            next: more,
            rows,
            total,
        }),
        PageAt::After(_) => Ok(Window {
            prev: !rows.is_empty(),
            next: more,
            rows,
            total,
        }),
        PageAt::Before(_) if !more => {
            let first = fetch(PageAt::First, LIST_PAGE + 1).await?;
            let more = first.rows.len() > LIST_PAGE as usize;
            let mut rows = first.rows;
            rows.truncate(LIST_PAGE as usize);
            Ok(Window {
                prev: false,
                next: more,
                rows,
                total: first.total,
            })
        }
        PageAt::Before(_) => {
            rows.reverse();
            Ok(Window {
                prev: true,
                next: !rows.is_empty(),
                rows,
                total,
            })
        }
    }
}

fn clip(s: &str) -> String {
    if s.chars().count() <= SUMMARY_CLIP {
        return s.to_owned();
    }
    let cut: String = s.chars().take(SUMMARY_CLIP).collect();
    format!("{cut}…")
}

pub(super) fn page<R, T>(
    w: Window<R>,
    items: Vec<T>,
    cursor: impl Fn(&R) -> String,
) -> ListPage<T> {
    ListPage {
        next: w.next.then(|| w.rows.last().map(&cursor)).flatten(),
        prev: w.prev.then(|| w.rows.first().map(&cursor)).flatten(),
        items,
        total: w.total,
    }
}

pub(super) fn log(list: &str, rows: usize, filters: usize, at: &PageAt, started: Instant) {
    tracing::info!(
        list,
        rows,
        filters,
        paged = !matches!(at, PageAt::First),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "library"
    );
}

pub struct LibraryService {
    pub(super) storage: Arc<dyn Storage>,
}

impl LibraryService {
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }

    pub async fn nodes(
        &self,
        f: NodeListFilter,
        sort: NodeSort,
        at: PageAt,
    ) -> Result<ListPage<LibraryNode>, ServiceError> {
        let started = Instant::now();
        let (storage, filter) = (&self.storage, &f);
        let w = window(&at, move |at, n| async move {
            storage.list_nodes(filter, sort, &at, n).await
        })
        .await?;
        let keys: Vec<String> = w.rows.iter().map(|r| r.node.handle_key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Node, &keys)
            .await?;
        let items = w
            .rows
            .iter()
            .zip(handles)
            .map(|(r, handle)| LibraryNode {
                handle,
                name: r.node.name.clone(),
                node_type: r.node.node_type,
                summary: r.summary.as_deref().map(clip),
            })
            .collect();
        log(
            "nodes",
            w.rows.len(),
            usize::from(f.node_type.is_some()),
            &at,
            started,
        );
        Ok(page(w, items, |r| node_cursor(sort, r)))
    }

    pub async fn documents(
        &self,
        f: DocListFilter,
        sort: DateSort,
        at: PageAt,
    ) -> Result<ListPage<LibraryDoc>, ServiceError> {
        let started = Instant::now();
        let (storage, filter) = (&self.storage, &f);
        let w = window(&at, move |at, n| async move {
            storage.list_documents(filter, sort, &at, n).await
        })
        .await?;
        let keys: Vec<String> = w.rows.iter().map(|r| r.doc.handle_key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Document, &keys)
            .await?;
        let items = w
            .rows
            .iter()
            .zip(handles)
            .map(|(r, handle)| LibraryDoc {
                handle,
                date: r.doc.date_label.clone(),
                kind: r.doc.kind,
                author: r.author,
                client: r.client.clone(),
                lang: r.lang.as_str().to_owned(),
                preview: first_line(&r.head),
            })
            .collect();
        let filters = [
            f.kind.is_some(),
            f.author.is_some(),
            f.from.is_some(),
            f.to.is_some(),
        ];
        let filters = filters.into_iter().filter(|set| *set).count();
        log("documents", w.rows.len(), filters, &at, started);
        Ok(page(w, items, doc_cursor))
    }

    pub async fn conversations(
        &self,
        at: PageAt,
    ) -> Result<ListPage<ConversationItem>, ServiceError> {
        let started = Instant::now();
        let storage = &self.storage;
        let w = window(&at, move |at, n| async move {
            storage.list_conversations(&at, n).await
        })
        .await?;
        let items = w.rows.iter().cloned().map(ConversationItem::from).collect();
        log("conversations", w.rows.len(), 0, &at, started);
        Ok(page(w, items, conversation_cursor))
    }

    pub async fn conversation(&self, id: Uuid) -> Result<Option<ConversationDetail>, ServiceError> {
        let started = Instant::now();
        let found: Option<(ConversationRow, String)> = self.storage.conversation(id).await?;
        if found.is_none() && !self.storage.tombstoned(&[id]).await?.is_empty() {
            return Err(invalid(
                "id",
                Issue::new(ErrorCode::Forgotten, "the conversation was forgotten"),
            ));
        }
        let detail = found.map(|(row, text)| ConversationDetail {
            item: row.into(),
            transcript: turns::parse(&text),
        });
        log(
            "conversation",
            usize::from(detail.is_some()),
            0,
            &PageAt::First,
            started,
        );
        Ok(detail)
    }
}
