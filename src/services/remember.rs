use std::time::Instant;

use uuid::Uuid;

use super::memory::{Candidate, Pick};
use super::memory::{MemoryService, ServiceError, field_error, now_ms};
use crate::domain::Change;
use crate::domain::change::{
    DocumentCreate, EdgeCreate, EdgeFields, EdgeSet, NodeAddAlias, NodeCreate, NodeDocumentAdd,
    NodeFields, NodeSet, PAYLOAD_V, STATUS_V,
};
use crate::domain::validate::{
    check_alias, check_alias_count, check_entity_count, check_kind, check_link_count, check_name,
    check_note, check_occurred_at, check_summary, check_text,
};
use crate::domain::{
    Author, DocKind, EdgeType, ErrorCode, HandleKind, Hlc, Issue, LangTag, NodeType,
    ThreadStatement, ThreadStatus, document_id, edge_id, fold, handle_key, normalize_text,
    parse_handle, text_hash,
};
use crate::schemas::{
    DocOutcome, DocStatus, FieldError, NodeOutcome, NodeStatus, RememberInput, RememberOutcome,
};
use crate::storage::{NewDocument, NewEdge, NewNode, NodeRef, StorageError, WriteTx};

pub(super) struct PlannedDoc {
    pub id: Uuid,
    pub hash: String,
    pub text: String,
    pub kind: DocKind,
    pub author: Author,
    pub lang: LangTag,
    pub occurred_at: Option<String>,
}

pub(super) struct PlannedEntity {
    pub key: Option<String>,
    pub node_type: NodeType,
    pub name: Option<String>,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
    pub status: Option<ThreadStatus>,
}

pub(super) enum Endpoint {
    Entity(usize),
    Handle(String),
}

pub(super) struct PlannedLink {
    pub from: Endpoint,
    pub to: Endpoint,
    pub edge_type: EdgeType,
    pub note: Option<String>,
}

pub(super) struct Plan {
    pub doc: Option<PlannedDoc>,
    pub entities: Vec<PlannedEntity>,
    pub links: Vec<PlannedLink>,
}

#[derive(Default)]
pub(super) struct Issues(pub Vec<FieldError>);

impl Issues {
    pub fn add(&mut self, path: impl Into<String>, issue: Issue) {
        self.0.push(field_error(path, issue));
    }

    pub fn check(&mut self, path: impl Into<String>, result: Result<(), Issue>) {
        if let Err(issue) = result {
            self.add(path, issue);
        }
    }

    pub fn take<T>(&mut self, path: impl Into<String>, result: Result<T, Issue>) -> Option<T> {
        result.map_err(|i| self.add(path, i)).ok()
    }
}

fn node_type_issue(given: &str) -> Issue {
    let all: Vec<&str> = NodeType::ALL.iter().map(NodeType::as_str).collect();
    Issue::new(
        ErrorCode::UnknownType,
        format!(
            "{given:?} is not a node type; use one of {}",
            all.join(", ")
        ),
    )
}

fn endpoint(given: &str, entities: &[PlannedEntity]) -> Result<Endpoint, Issue> {
    if let Ok((HandleKind::Node, key)) = parse_handle(given) {
        return Ok(Endpoint::Handle(key));
    }
    let wanted = fold(given);
    let hits: Vec<usize> = entities
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.name.as_deref().is_some_and(|n| fold(n) == wanted)
                || e.aliases.iter().any(|a| fold(a) == wanted)
        })
        .map(|(i, _)| i)
        .collect();
    match hits.as_slice() {
        [i] => Ok(Endpoint::Entity(*i)),
        [] => Err(Issue::new(
            ErrorCode::UnresolvedLink,
            format!("{given:?} matches no entity of this call; add it to entities or use a handle"),
        )),
        _ => Err(Issue::new(
            ErrorCode::AmbiguousLink,
            format!("{given:?} matches several entities of this call; use a handle"),
        )),
    }
}

// Reads the raw author: the planned document falls back to `agent` on an invalid one.
fn check_status_source(input: &RememberInput, entities: &[PlannedEntity], issues: &mut Issues) {
    let by_agent = input
        .author
        .as_deref()
        .map_or(Ok(Author::Agent), str::parse::<Author>)
        == Ok(Author::Agent);
    for (i, _) in entities
        .iter()
        .enumerate()
        .filter(|(_, e)| e.status.is_some())
    {
        let issue = if input.text.is_none() {
            Issue::new(ErrorCode::FieldWithoutText, "only valid together with text")
        } else if by_agent {
            Issue::new(ErrorCode::UserOnly, "status needs `author: \"user\"`")
        } else {
            continue;
        };
        issues.add(format!("entities[{i}].status"), issue);
    }
}

impl MemoryService {
    pub(super) fn plan(&self, input: &RememberInput) -> Result<Plan, Vec<FieldError>> {
        let mut issues = Issues::default();
        let doc = self.plan_doc(input, &mut issues);
        issues.check("entities", check_entity_count(input.entities.len()));
        let entities: Vec<PlannedEntity> = input
            .entities
            .iter()
            .enumerate()
            .map(|(i, e)| self.plan_entity(i, e, &mut issues))
            .collect();
        check_status_source(input, &entities, &mut issues);
        for (j, e) in entities.iter().enumerate() {
            let twin = entities[..j].iter().any(|p| {
                p.node_type == e.node_type
                    && (e.node_type == NodeType::Self_
                        || e.name
                            .as_deref()
                            .zip(p.name.as_deref())
                            .is_some_and(|(a, b)| fold(a) == fold(b)))
            });
            if twin {
                issues.add(
                    format!("entities[{j}]"),
                    Issue::new(
                        ErrorCode::DuplicateEntity,
                        "same entity given twice in one call",
                    ),
                );
            }
        }
        if input.text.is_none() && input.entities.is_empty() {
            issues.add(
                "text",
                Issue::new(ErrorCode::EmptyWrite, "give text, entities or both"),
            );
        }
        issues.check("links", check_link_count(input.links.len()));
        let links: Vec<PlannedLink> = input
            .links
            .iter()
            .enumerate()
            .filter_map(|(j, l)| self.plan_link(j, l, &entities, &mut issues))
            .collect();
        if issues.0.is_empty() {
            Ok(Plan {
                doc,
                entities,
                links,
            })
        } else {
            Err(issues.0)
        }
    }

    fn plan_doc(&self, input: &RememberInput, issues: &mut Issues) -> Option<PlannedDoc> {
        let Some(text) = &input.text else {
            let extras = [
                ("kind", input.kind.is_some()),
                ("occurred_at", input.occurred_at.is_some()),
                ("lang", input.lang.is_some()),
                ("author", input.author.is_some()),
            ];
            for (path, _) in extras.iter().filter(|(_, present)| *present) {
                issues.add(
                    *path,
                    Issue::new(ErrorCode::FieldWithoutText, "only valid together with text"),
                );
            }
            return None;
        };
        let text = normalize_text(text);
        issues.check("text", check_text(&text));
        let kind = match input.kind.as_deref() {
            Some(k) => issues
                .take("kind", k.parse::<DocKind>())
                .inspect(|k| issues.check("kind", check_kind(*k))),
            None => Some(DocKind::Reflection),
        };
        let author = match input.author.as_deref() {
            Some(a) => issues.take("author", a.parse::<Author>()),
            None => Some(Author::Agent),
        };
        if let Some(d) = &input.occurred_at {
            issues.check("occurred_at", check_occurred_at(d));
        }
        let lang = match input.lang.as_deref() {
            Some(l) => issues.take("lang", LangTag::new(l)),
            None => Some(self.english.detect_lang(&text)),
        };
        let hash = text_hash(&text);
        Some(PlannedDoc {
            id: document_id(&hash),
            hash,
            text,
            kind: kind.unwrap_or(DocKind::Reflection),
            author: author.unwrap_or(Author::Agent),
            lang: lang.unwrap_or_else(LangTag::und),
            occurred_at: input.occurred_at.clone(),
        })
    }
}

impl MemoryService {
    fn plan_entity(
        &self,
        i: usize,
        e: &crate::schemas::EntityInput,
        issues: &mut Issues,
    ) -> PlannedEntity {
        let at = |field: &str| format!("entities[{i}].{field}");
        let node_type = e
            .node_type
            .parse::<NodeType>()
            .map_err(|_| node_type_issue(&e.node_type));
        let node_type = issues.take(at("type"), node_type);
        let status = e
            .status
            .as_deref()
            .and_then(|s| issues.take(at("status"), s.parse::<ThreadStatus>()));
        if status.is_some() && node_type.is_some_and(|t| t != NodeType::OpenThread) {
            issues.add(
                at("status"),
                Issue::new(ErrorCode::TypeMismatch, "only an OpenThread has a status"),
            );
        }
        let node_type = node_type.unwrap_or(NodeType::Item);
        let key = e.reference.as_deref().and_then(|r| {
            let parsed = parse_handle(r).and_then(|(kind, key)| match kind {
                HandleKind::Node => Ok(key),
                HandleKind::Document => Err(Issue::new(
                    ErrorCode::InvalidHandle,
                    format!("{r:?} is a document handle; ref needs a node handle"),
                )),
            });
            issues.take(at("ref"), parsed)
        });
        let name = e.name.as_deref().map(str::trim).map(str::to_owned);
        match &name {
            Some(n) => issues.check(at("name"), check_name(n)),
            None if e.reference.is_none() => issues.add(
                at("name"),
                Issue::new(ErrorCode::Empty, "name or ref is required"),
            ),
            None => {}
        }
        issues.check(at("aliases"), check_alias_count(e.aliases.len()));
        let aliases: Vec<String> = e.aliases.iter().map(|a| a.trim().to_owned()).collect();
        for (k, a) in aliases.iter().enumerate() {
            issues.check(format!("entities[{i}].aliases[{k}]"), check_alias(a));
        }
        let summary = e.summary.as_deref().map(str::trim).map(str::to_owned);
        if let Some(s) = &summary {
            issues.check(at("summary"), check_summary(s));
        }
        PlannedEntity {
            key,
            node_type,
            name,
            aliases,
            summary,
            status,
        }
    }

    fn plan_link(
        &self,
        j: usize,
        l: &crate::schemas::LinkInput,
        entities: &[PlannedEntity],
        issues: &mut Issues,
    ) -> Option<PlannedLink> {
        let edge_type = issues.take(format!("links[{j}].type"), EdgeType::new(&l.edge_type));
        let from = issues.take(format!("links[{j}].from"), endpoint(&l.from, entities));
        let to = issues.take(format!("links[{j}].to"), endpoint(&l.to, entities));
        let note = l.note.as_deref().map(str::trim).map(str::to_owned);
        if let Some(n) = &note {
            issues.check(format!("links[{j}].note"), check_note(n));
        }
        let (from, to) = (from?, to?);
        let same = match (&from, &to) {
            (Endpoint::Entity(a), Endpoint::Entity(b)) => a == b,
            (Endpoint::Handle(a), Endpoint::Handle(b)) => a == b,
            _ => false,
        };
        if same {
            issues.add(
                format!("links[{j}].to"),
                Issue::new(ErrorCode::SelfLink, "a link needs two different ends"),
            );
        }
        Some(PlannedLink {
            from,
            to,
            edge_type: edge_type?,
            note,
        })
    }
}

type Lookup<T> = Result<Result<T, Issue>, StorageError>;

pub(super) struct Resolved {
    pub id: Uuid,
    pub key: String,
    pub node_type: NodeType,
    pub name: String,
    pub name_norm: String,
    pub new: bool,
}

pub(super) struct Resolution {
    pub nodes: Vec<Resolved>,
    pub links: Vec<(Uuid, Uuid)>,
}

impl MemoryService {
    async fn lookup_ref(&self, tx: &mut dyn WriteTx, key: &str) -> Lookup<NodeRef> {
        let rows = tx.nodes_by_prefix(key).await?;
        let cands: Vec<Candidate> = rows
            .iter()
            .map(|n| Candidate {
                key: n.handle_key.clone(),
                label: format!("{} [{}]", n.name, n.node_type),
            })
            .collect();
        Ok(
            match self
                .pick(HandleKind::Node, &format!("n:{key}"), &cands)
                .await?
            {
                Pick::One(i) => Ok(rows[i].clone()),
                Pick::Bad(issue) => Err(issue),
            },
        )
    }

    async fn lookup_entity(
        &self,
        tx: &mut dyn WriteTx,
        e: &PlannedEntity,
    ) -> Lookup<Option<NodeRef>> {
        if let Some(key) = &e.key {
            return Ok(match self.lookup_ref(tx, key).await? {
                Ok(n) if n.node_type != e.node_type => Err(Issue::new(
                    ErrorCode::TypeMismatch,
                    format!(
                        "handle is a {} but the entity says {}",
                        n.node_type, e.node_type
                    ),
                )),
                Ok(n) => Ok(Some(n)),
                Err(issue) => Err(issue),
            });
        }
        if e.node_type == NodeType::Self_ {
            return Ok(Ok(tx.self_node().await?));
        }
        let name = e.name.as_deref().unwrap_or_default();
        Ok(Ok(tx.find_by_norm(e.node_type, &fold(name)).await?))
    }

    pub(super) async fn resolve(
        &self,
        tx: &mut dyn WriteTx,
        plan: &Plan,
    ) -> Result<Resolution, ServiceError> {
        let mut issues = Issues::default();
        let mut slots: Vec<Option<Resolved>> = Vec::new();
        for (i, e) in plan.entities.iter().enumerate() {
            let path = format!("entities[{i}]");
            let found = match self.lookup_entity(tx, e).await? {
                Ok(found) => found,
                Err(issue) => {
                    issues.add(path, issue);
                    slots.push(None);
                    continue;
                }
            };
            let resolved = match found {
                Some(n) => Resolved {
                    id: n.id,
                    key: n.handle_key,
                    node_type: n.node_type,
                    name_norm: fold(&n.name),
                    name: n.name,
                    new: false,
                },
                None if e.status.is_some() => {
                    issues.add(
                        format!("{path}.status"),
                        Issue::new(
                            ErrorCode::UnknownThread,
                            "no thread has this name or alias; find it with recall and use `ref`",
                        ),
                    );
                    slots.push(None);
                    continue;
                }
                None => {
                    let id = Uuid::now_v7();
                    let name = e.name.clone().unwrap_or_default();
                    Resolved {
                        id,
                        key: handle_key(&id),
                        node_type: e.node_type,
                        name_norm: fold(&name),
                        name,
                        new: true,
                    }
                }
            };
            if slots.iter().flatten().any(|r| r.id == resolved.id) {
                issues.add(
                    path,
                    Issue::new(
                        ErrorCode::DuplicateEntity,
                        "resolves to a node already in this call",
                    ),
                );
                slots.push(None);
            } else {
                slots.push(Some(resolved));
            }
        }
        let mut links = Vec::new();
        for (j, l) in plan.links.iter().enumerate() {
            let from = self.endpoint_id(tx, &l.from, &slots).await?;
            let to = self.endpoint_id(tx, &l.to, &slots).await?;
            let from = from
                .map_err(|i| issues.add(format!("links[{j}].from"), i))
                .ok();
            let to = to.map_err(|i| issues.add(format!("links[{j}].to"), i)).ok();
            if let (Some(Some(a)), Some(Some(b))) = (from, to) {
                if a == b {
                    issues.add(
                        format!("links[{j}].to"),
                        Issue::new(ErrorCode::SelfLink, "a link needs two different ends"),
                    );
                }
                links.push((a, b));
            }
        }
        if !issues.0.is_empty() {
            return Err(ServiceError::Invalid(issues.0));
        }
        let nodes: Vec<Resolved> = slots.into_iter().flatten().collect();
        Ok(Resolution { nodes, links })
    }

    async fn endpoint_id(
        &self,
        tx: &mut dyn WriteTx,
        ep: &Endpoint,
        slots: &[Option<Resolved>],
    ) -> Lookup<Option<Uuid>> {
        match ep {
            Endpoint::Entity(i) => Ok(Ok(slots.get(*i).and_then(Option::as_ref).map(|r| r.id))),
            Endpoint::Handle(key) => Ok(self.lookup_ref(tx, key).await?.map(|n| Some(n.id))),
        }
    }
}

struct Writer<'a> {
    svc: &'a MemoryService,
    tx: Box<dyn WriteTx>,
    changes: u32,
}

impl Writer<'_> {
    async fn record(&mut self, change: Change) -> Result<Hlc, StorageError> {
        let hlc = self.svc.record(&mut *self.tx, change).await?;
        self.changes += 1;
        Ok(hlc)
    }
}

fn outcome_status(new: bool, changed: bool) -> NodeStatus {
    match (new, changed) {
        (true, _) => NodeStatus::New,
        (false, true) => NodeStatus::Updated,
        (false, false) => NodeStatus::Unchanged,
    }
}

impl MemoryService {
    async fn write_doc(
        &self,
        w: &mut Writer<'_>,
        d: &PlannedDoc,
        client: &str,
        at: i64,
    ) -> Result<DocStatus, StorageError> {
        if w.tx.document_exists(d.id).await? {
            return Ok(DocStatus::Duplicate);
        }
        w.tx.insert_document(&NewDocument {
            id: d.id,
            handle_key: handle_key(&d.id),
            kind: d.kind,
            author: d.author,
            client: client.to_owned(),
            lang: d.lang.clone(),
            text: d.text.clone(),
            text_hash: d.hash.clone(),
            occurred_at: d.occurred_at.clone(),
            at_ms: at,
        })
        .await?;
        w.record(Change::DocumentCreate(
            d.id,
            DocumentCreate {
                v: PAYLOAD_V,
                kind: d.kind,
                author: d.author,
                client: client.to_owned(),
                lang: d.lang.clone(),
                text: d.text.clone(),
                text_hash: d.hash.clone(),
                occurred_at: d.occurred_at.clone(),
                created_at: at,
            },
        ))
        .await?;
        Ok(DocStatus::New)
    }
}

impl MemoryService {
    async fn write_entity(
        &self,
        w: &mut Writer<'_>,
        e: &PlannedEntity,
        r: &Resolved,
        doc_id: Option<Uuid>,
        at: i64,
    ) -> Result<NodeStatus, StorageError> {
        let mut changed = false;
        if r.new {
            w.tx.insert_node(&NewNode {
                id: r.id,
                handle_key: r.key.clone(),
                node_type: r.node_type,
                name: r.name.clone(),
                name_norm: r.name_norm.clone(),
                summary: e.summary.clone(),
                at_ms: at,
            })
            .await?;
            w.record(Change::NodeCreate(
                r.id,
                NodeCreate {
                    v: PAYLOAD_V,
                    node_type: r.node_type,
                    name: r.name.clone(),
                    summary: e.summary.clone(),
                    created_at: at,
                },
            ))
            .await?;
        } else if let Some(s) = &e.summary
            && w.tx.node_summary(r.id).await?.as_deref() != Some(s)
        {
            w.tx.set_node_summary(r.id, s, at).await?;
            w.record(Change::NodeUpdate(
                r.id,
                NodeSet {
                    v: PAYLOAD_V,
                    set: NodeFields {
                        name: None,
                        summary: Some(s.clone()),
                        status: None,
                    },
                },
            ))
            .await?;
            changed = true;
        }
        if let Some(status) = e.status {
            changed |= self.write_status(w, r.id, status).await?;
        }
        for alias in &e.aliases {
            let norm = fold(alias);
            if norm == r.name_norm || !w.tx.insert_alias(r.id, alias, &norm, at).await? {
                continue;
            }
            w.record(Change::NodeAddAlias(
                r.id,
                NodeAddAlias {
                    v: PAYLOAD_V,
                    alias: alias.clone(),
                },
            ))
            .await?;
            changed = true;
        }
        if let Some(document_id) = doc_id
            && w.tx.link_node_document(r.id, document_id, at).await?
        {
            w.record(Change::NodeDocumentAdd(
                r.id,
                NodeDocumentAdd {
                    v: PAYLOAD_V,
                    document_id,
                },
            ))
            .await?;
        }
        Ok(outcome_status(r.new, changed))
    }

    /// Opening always records, to move the statement time; a second close keeps the first date.
    async fn write_status(
        &self,
        w: &mut Writer<'_>,
        id: Uuid,
        status: ThreadStatus,
    ) -> Result<bool, StorageError> {
        let closed = |s: ThreadStatement| s.status == ThreadStatus::Closed;
        if status == ThreadStatus::Closed && w.tx.thread_statement(id).await?.is_some_and(closed) {
            return Ok(false);
        }
        let hlc = w
            .record(Change::NodeUpdate(
                id,
                NodeSet {
                    v: STATUS_V,
                    set: NodeFields {
                        status: Some(status),
                        ..NodeFields::default()
                    },
                },
            ))
            .await?;
        let at_ms = hlc.ms as i64;
        w.tx.set_thread_statement(id, ThreadStatement { status, at_ms })
            .await?;
        Ok(true)
    }

    async fn write_link(
        &self,
        w: &mut Writer<'_>,
        l: &PlannedLink,
        (src, dst): (Uuid, Uuid),
        doc_id: Option<Uuid>,
        at: i64,
    ) -> Result<LinkStatus, StorageError> {
        let id = edge_id(&src, &dst, &l.edge_type);
        match w.tx.edge_note(id).await? {
            None => {
                w.tx.insert_edge(&NewEdge {
                    id,
                    src,
                    dst,
                    edge_type: l.edge_type.as_str().to_owned(),
                    note: l.note.clone(),
                    source_doc_id: doc_id,
                    at_ms: at,
                })
                .await?;
                w.record(Change::EdgeCreate(
                    id,
                    EdgeCreate {
                        v: PAYLOAD_V,
                        src_id: src,
                        dst_id: dst,
                        edge_type: l.edge_type.clone(),
                        note: l.note.clone(),
                        source_doc_id: doc_id,
                        created_at: at,
                    },
                ))
                .await?;
                Ok(LinkStatus::New)
            }
            Some(old) => match &l.note {
                Some(n) if old.as_deref() != Some(n) => {
                    w.tx.set_edge_note(id, n, at).await?;
                    w.record(Change::EdgeUpdate(
                        id,
                        EdgeSet {
                            v: PAYLOAD_V,
                            set: EdgeFields {
                                note: Some(n.clone()),
                            },
                        },
                    ))
                    .await?;
                    Ok(LinkStatus::Updated)
                }
                _ => Ok(LinkStatus::Unchanged),
            },
        }
    }
}

enum LinkStatus {
    New,
    Updated,
    Unchanged,
}

impl MemoryService {
    pub async fn remember(
        &self,
        input: RememberInput,
        client: &str,
    ) -> Result<RememberOutcome, ServiceError> {
        let started = Instant::now();
        let result = self.remember_tx(&input, client).await;
        let elapsed_ms = started.elapsed().as_millis() as u64;
        match &result {
            Ok((out, changes)) => {
                let count = |s: NodeStatus| out.nodes.iter().filter(|n| n.status == s).count();
                let doc = match &out.document {
                    None => "none",
                    Some(d) if d.status == DocStatus::New => "new",
                    Some(_) => "duplicate",
                };
                tracing::info!(
                    client,
                    doc,
                    nodes_new = count(NodeStatus::New),
                    nodes_updated = count(NodeStatus::Updated),
                    nodes_unchanged = count(NodeStatus::Unchanged),
                    links_new = out.links_new,
                    links_updated = out.links_updated,
                    near_dups = out.possible_duplicates.len(),
                    changes,
                    elapsed_ms,
                    "remember"
                );
            }
            Err(ServiceError::Invalid(issues)) => {
                let codes: Vec<&str> = issues.iter().map(|i| i.code.as_str()).collect();
                tracing::info!(
                    issues = issues.len(),
                    codes = codes.join(","),
                    "remember rejected"
                );
            }
            Err(ServiceError::Storage(_)) => {}
        }
        result.map(|(out, _)| out)
    }

    async fn remember_tx(
        &self,
        input: &RememberInput,
        client: &str,
    ) -> Result<(RememberOutcome, u32), ServiceError> {
        let plan = self.plan(input).map_err(ServiceError::Invalid)?;
        let at = now_ms();
        let mut w = Writer {
            svc: self,
            tx: self.storage.begin_write().await?,
            changes: 0,
        };
        let doc_id = plan.doc.as_ref().map(|d| d.id);
        if let Some(id) = doc_id
            && w.tx.is_tombstoned(id).await?
        {
            return Err(ServiceError::Invalid(vec![field_error(
                "text",
                Issue::new(
                    ErrorCode::Forgotten,
                    "this exact text was forgotten and cannot be saved again",
                ),
            )]));
        }
        let resolution = self.resolve(&mut *w.tx, &plan).await?;
        let doc_status = match &plan.doc {
            Some(d) => Some(self.write_doc(&mut w, d, client, at).await?),
            None => None,
        };
        let mut statuses = Vec::with_capacity(plan.entities.len());
        for (e, r) in plan.entities.iter().zip(&resolution.nodes) {
            statuses.push(self.write_entity(&mut w, e, r, doc_id, at).await?);
        }
        let (mut links_new, mut links_updated, mut links_unchanged) = (0, 0, 0);
        for (l, ends) in plan.links.iter().zip(&resolution.links) {
            match self.write_link(&mut w, l, *ends, doc_id, at).await? {
                LinkStatus::New => links_new += 1,
                LinkStatus::Updated => links_updated += 1,
                LinkStatus::Unchanged => links_unchanged += 1,
            }
        }
        let changes = w.changes;
        w.tx.commit().await?;
        let node_keys: Vec<String> = resolution.nodes.iter().map(|r| r.key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Node, &node_keys)
            .await?;
        let document = match (&plan.doc, doc_status) {
            (Some(d), Some(status)) => {
                let key = [handle_key(&d.id)];
                let handle = self
                    .storage
                    .shortest_handles(HandleKind::Document, &key)
                    .await?
                    .into_iter()
                    .next()
                    .ok_or(StorageError::Corrupt("missing handle"))?;
                Some(DocOutcome { handle, status })
            }
            _ => None,
        };
        let possible_duplicates = self
            .near_duplicates(&plan, &resolution, &statuses, &handles)
            .await;
        let nodes = resolution
            .nodes
            .into_iter()
            .zip(handles)
            .zip(statuses)
            .map(|((r, handle), status)| NodeOutcome {
                handle,
                name: r.name,
                node_type: r.node_type,
                status,
            })
            .collect();
        let out = RememberOutcome {
            document,
            nodes,
            links_new,
            links_updated,
            links_unchanged,
            possible_duplicates,
        };
        Ok((out, changes))
    }
}
