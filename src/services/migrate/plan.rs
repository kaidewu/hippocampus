use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use uuid::Uuid;

use super::MigrateError;
use super::source::{SourceRows, SrcNode, SrcOriginal, SrcProfile};
use crate::domain::validate::check_occurred_at;
use crate::domain::{
    Author, DocKind, EdgeType, EnglishCheck, LangTag, NodeType, OriginalEntity, OriginalField,
    PersonaSection, document_id, edge_id, fold, handle_key, normalize_text, text_hash,
};
use crate::schemas::{EntityCount, MigrationReport, ReasonCount};
use crate::storage::{NewAttachment, NewConversation, NewDocument, NewEdge, NewNode, NewOriginal};

mod archive;

pub use archive::PlannedBlob;

const CLIENT: &str = "agent-k";
const NOTE_MERGED_PREFIX: &str = "note@edge:";

#[derive(Clone, Debug)]
pub struct PlannedAlias {
    pub node_id: Uuid,
    pub alias: String,
    pub norm: String,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct PlannedLink {
    pub node_id: Uuid,
    pub doc_id: Uuid,
    pub at_ms: i64,
}

#[derive(Debug)]
pub struct Plan {
    pub source_sha256: String,
    pub nodes: Vec<NewNode>,
    pub aliases: Vec<PlannedAlias>,
    pub documents: Vec<NewDocument>,
    pub links: Vec<PlannedLink>,
    pub edges: Vec<(NewEdge, EdgeType)>,
    pub originals: Vec<NewOriginal>,
    pub persona: Vec<(PersonaSection, String)>,
    pub blobs: Vec<PlannedBlob>,
    pub attachments: Vec<NewAttachment>,
    pub conversations: Vec<NewConversation>,
    pub report: MigrationReport,
}

#[derive(Clone, Debug, Default)]
pub struct Tally(Vec<(String, u64)>);

impl Tally {
    pub fn with(reasons: &[&str]) -> Self {
        Self(reasons.iter().map(|r| ((*r).to_owned(), 0)).collect())
    }

    pub fn bump_by(&mut self, reason: &str, n: u64) {
        match self.0.iter_mut().find(|(r, _)| r == reason) {
            Some((_, c)) => *c += n,
            None => self.0.push((reason.to_owned(), n)),
        }
    }

    pub fn bump(&mut self, reason: &str) {
        self.bump_by(reason, 1);
    }

    pub fn total(&self) -> u64 {
        self.0.iter().map(|(_, n)| n).sum()
    }

    fn counts(&self, keep_zero: bool) -> Vec<ReasonCount> {
        self.0
            .iter()
            .filter(|(_, n)| keep_zero || *n > 0)
            .map(|(r, n)| ReasonCount {
                reason: r.clone(),
                n: *n,
            })
            .collect()
    }

    pub fn all(&self) -> Vec<ReasonCount> {
        self.counts(true)
    }

    pub fn nonzero(&self) -> Vec<ReasonCount> {
        self.counts(false)
    }
}

pub fn entity_count(
    entity: &'static str,
    source: u64,
    planned: u64,
    dropped: &Tally,
    added: &Tally,
) -> Result<EntityCount, MigrateError> {
    if source + added.total() != planned + dropped.total() {
        return Err(MigrateError::PlanMismatch { entity });
    }
    Ok(EntityCount {
        entity,
        source,
        planned,
        dropped: dropped.nonzero(),
        added: added.nonzero(),
    })
}

fn bad(table: &'static str, id: i64, what: &'static str) -> MigrateError {
    MigrateError::BadSource { table, id, what }
}

struct NodeInfo {
    id: Uuid,
    ms: i64,
    name: String,
    summary: String,
    norm: String,
    folds: HashSet<String>,
}

struct EdgeInfo {
    id: Uuid,
    ms: i64,
    note: String,
}

struct Build<'a> {
    english: &'a EnglishCheck,
    nodes: Vec<NewNode>,
    aliases: Vec<PlannedAlias>,
    documents: Vec<NewDocument>,
    links: Vec<PlannedLink>,
    edges: Vec<(NewEdge, EdgeType)>,
    originals: Vec<NewOriginal>,
    persona: Vec<(PersonaSection, String)>,
    blobs: Vec<PlannedBlob>,
    attachments: Vec<NewAttachment>,
    conversations: Vec<NewConversation>,
    node_info: HashMap<i64, NodeInfo>,
    dropped_nodes: HashSet<i64>,
    doc_ids: HashMap<i64, Uuid>,
    doc_ms: HashMap<i64, i64>,
    edge_info: HashMap<i64, EdgeInfo>,
    dropped_edges: HashSet<i64>,
    nodes_dropped: Tally,
    aliases_dropped: Tally,
    aliases_added: Tally,
    edges_dropped: Tally,
    docs_dropped: Tally,
    links_dropped: Tally,
    originals_dropped: Tally,
    persona_dropped: Tally,
    attachments_dropped: Tally,
    types: Tally,
    folded: Tally,
    langs: Tally,
}

impl<'a> Build<'a> {
    fn new(english: &'a EnglishCheck) -> Self {
        Self {
            english,
            nodes: Vec::new(),
            aliases: Vec::new(),
            documents: Vec::new(),
            links: Vec::new(),
            edges: Vec::new(),
            originals: Vec::new(),
            persona: Vec::new(),
            blobs: Vec::new(),
            attachments: Vec::new(),
            conversations: Vec::new(),
            node_info: HashMap::new(),
            dropped_nodes: HashSet::new(),
            doc_ids: HashMap::new(),
            doc_ms: HashMap::new(),
            edge_info: HashMap::new(),
            dropped_edges: HashSet::new(),
            nodes_dropped: Tally::with(&["dropped_type"]),
            aliases_dropped: Tally::with(&["dropped_node", "empty", "same_as_name", "duplicate"]),
            aliases_added: Tally::with(&["original_name"]),
            edges_dropped: Tally::with(&["dropped_node"]),
            docs_dropped: Tally::with(&["duplicate_text"]),
            links_dropped: Tally::with(&["dropped_node", "duplicate"]),
            originals_dropped: Tally::with(&["dropped_node", "same_as_current", "duplicate_text"]),
            persona_dropped: Tally::with(&["empty_profile"]),
            attachments_dropped: Tally::with(&["dropped_node", "duplicate"]),
            types: Tally::with(&[
                "Formulation->Theme",
                "Injury->Health",
                "Garment->Item",
                "Outfit->Item",
                "Occasion->dropped",
            ]),
            folded: Tally::with(&["occurred_at", "confidence", "valid_from"]),
            langs: Tally::default(),
        }
    }

    fn node_ref(
        &self,
        table: &'static str,
        id: i64,
        node: i64,
    ) -> Result<Option<Uuid>, MigrateError> {
        match self.node_info.get(&node) {
            Some(info) => Ok(Some(info.id)),
            None if self.dropped_nodes.contains(&node) => Ok(None),
            None => Err(bad(table, id, "dangling node reference")),
        }
    }
}

fn parse_aliases(n: &SrcNode) -> Result<Vec<String>, MigrateError> {
    match &n.aliases {
        None => Ok(Vec::new()),
        Some(raw) => serde_json::from_str(raw)
            .map_err(|_| bad("nodes", n.id, "aliases is not a JSON string array")),
    }
}

fn map_type(name: &str) -> Option<(Option<NodeType>, Option<&'static str>)> {
    Some(match name {
        "Formulation" => (Some(NodeType::Theme), Some("Formulation->Theme")),
        "Injury" => (Some(NodeType::Health), Some("Injury->Health")),
        "Garment" => (Some(NodeType::Item), Some("Garment->Item")),
        "Outfit" => (Some(NodeType::Item), Some("Outfit->Item")),
        "Occasion" => (None, Some("Occasion->dropped")),
        other => (NodeType::from_str(other).ok()?.into(), None),
    })
}

impl Build<'_> {
    fn nodes(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        let mut taken: HashSet<(NodeType, String)> = HashSet::new();
        for n in &src.nodes {
            let aliases = parse_aliases(n)?;
            let (node_type, label) =
                map_type(&n.type_name).ok_or_else(|| bad("nodes", n.id, "unknown node type"))?;
            if let Some(label) = label {
                self.types.bump(label);
            }
            let Some(node_type) = node_type else {
                self.nodes_dropped.bump("dropped_type");
                self.aliases_dropped
                    .bump_by("dropped_node", aliases.len() as u64);
                self.dropped_nodes.insert(n.id);
                continue;
            };
            let name = n.name.trim();
            if name.is_empty() {
                return Err(bad("nodes", n.id, "empty node name"));
            }
            let norm = fold(name);
            if !taken.insert((node_type, norm.clone())) {
                return Err(bad("nodes", n.id, "name collides after type mapping"));
            }
            let id = Uuid::now_v7();
            let summary = n
                .summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            self.nodes.push(NewNode {
                id,
                handle_key: handle_key(&id),
                node_type,
                name: name.to_owned(),
                name_norm: norm.clone(),
                summary: summary.map(str::to_owned),
                at_ms: n.created_ms,
            });
            let folds = self.alias_list(id, n.created_ms, &norm, &aliases);
            self.node_info.insert(
                n.id,
                NodeInfo {
                    id,
                    ms: n.created_ms,
                    name: normalize_text(name),
                    summary: normalize_text(summary.unwrap_or_default()),
                    norm,
                    folds,
                },
            );
        }
        Ok(())
    }

    fn alias_list(
        &mut self,
        id: Uuid,
        ms: i64,
        name_norm: &str,
        raw: &[String],
    ) -> HashSet<String> {
        let mut folds = HashSet::new();
        for a in raw {
            let alias = a.trim();
            let norm = fold(alias);
            if alias.is_empty() {
                self.aliases_dropped.bump("empty");
            } else if norm == name_norm {
                self.aliases_dropped.bump("same_as_name");
            } else if !folds.insert(norm.clone()) {
                self.aliases_dropped.bump("duplicate");
            } else {
                self.aliases.push(PlannedAlias {
                    node_id: id,
                    alias: alias.to_owned(),
                    norm,
                    at_ms: ms,
                });
            }
        }
        folds
    }
}

fn classify(o: &SrcOriginal) -> Result<(OriginalEntity, OriginalField), MigrateError> {
    Ok(match (o.kind.as_str(), o.field.as_str()) {
        ("node", "canonical_name") => (OriginalEntity::Node, OriginalField::Name),
        ("node", "summary") => (OriginalEntity::Node, OriginalField::Summary),
        ("edge", "note") => (OriginalEntity::Edge, OriginalField::Note),
        ("edge", f) if f.starts_with(NOTE_MERGED_PREFIX) => {
            (OriginalEntity::Edge, OriginalField::NoteMerged)
        }
        ("document", "text") => (OriginalEntity::Document, OriginalField::Text),
        _ => {
            return Err(bad(
                "translation_originals",
                o.row_id,
                "unknown original field",
            ));
        }
    })
}

fn original_lang(o: &SrcOriginal) -> Result<LangTag, MigrateError> {
    LangTag::new(&o.lang).map_err(|_| bad("translation_originals", o.row_id, "bad language tag"))
}

fn doc_kind(id: i64, kind: &str) -> Result<(DocKind, Author), MigrateError> {
    Ok(match kind {
        "reflection" | "conversation" => (DocKind::Reflection, Author::Agent),
        "journal" => (DocKind::Journal, Author::User),
        "analysis" => (DocKind::Analysis, Author::User),
        _ => return Err(bad("documents", id, "unknown document kind")),
    })
}

impl Build<'_> {
    fn documents(
        &mut self,
        src: &SourceRows,
        orig: &HashMap<i64, &SrcOriginal>,
    ) -> Result<(), MigrateError> {
        let mut survivors: HashMap<Uuid, String> = HashMap::new();
        for d in &src.docs {
            let (kind, author) = doc_kind(d.id, &d.kind)?;
            let agentk = normalize_text(&d.text);
            let original = orig.get(&d.id).copied();
            let (text, lang, label) = match original {
                Some(o) => (normalize_text(&o.text), original_lang(o)?, "original"),
                None => (
                    agentk.clone(),
                    self.english.detect_lang(&agentk),
                    "detected",
                ),
            };
            if text.is_empty() {
                return Err(bad("documents", d.id, "empty document text"));
            }
            let occurred_at = match &d.occurred_at {
                Some(s) => {
                    check_occurred_at(s)
                        .map_err(|_| bad("documents", d.id, "invalid occurred_at"))?;
                    Some(s.clone())
                }
                None => None,
            };
            let hash = text_hash(&text);
            let id = document_id(&hash);
            self.doc_ids.insert(d.id, id);
            self.doc_ms.insert(d.id, d.created_ms);
            if let Some(first) = survivors.get(&id) {
                if *first != agentk {
                    return Err(bad(
                        "documents",
                        d.id,
                        "duplicate text with a different translation",
                    ));
                }
                self.docs_dropped.bump("duplicate_text");
                if original.is_some() {
                    self.originals_dropped.bump("duplicate_text");
                }
                continue;
            }
            self.langs.bump(&format!("{label}:{}", lang.as_str()));
            if original.is_some() {
                if agentk == text {
                    self.originals_dropped.bump("same_as_current");
                } else {
                    self.originals.push(NewOriginal {
                        entity_id: id,
                        entity: OriginalEntity::Document,
                        field: OriginalField::Text,
                        lang: LangTag::new("en")
                            .map_err(|_| bad("documents", d.id, "bad language tag"))?,
                        text: agentk.clone(),
                        at_ms: d.created_ms,
                    });
                }
            }
            survivors.insert(id, agentk);
            self.documents.push(NewDocument {
                id,
                handle_key: handle_key(&id),
                kind,
                author,
                client: CLIENT.to_owned(),
                lang,
                text,
                text_hash: hash,
                occurred_at,
                at_ms: d.created_ms,
            });
        }
        Ok(())
    }

    fn links(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        let mut seen: HashSet<(Uuid, Uuid)> = HashSet::new();
        for l in &src.links {
            let doc = *self
                .doc_ids
                .get(&l.doc_id)
                .ok_or_else(|| bad("node_document", l.node_id, "dangling document reference"))?;
            let Some(node) = self.node_ref("node_document", l.node_id, l.node_id)? else {
                self.links_dropped.bump("dropped_node");
                continue;
            };
            if !seen.insert((node, doc)) {
                self.links_dropped.bump("duplicate");
                continue;
            }
            let at_ms = self.doc_ms.get(&l.doc_id).copied().unwrap_or_default();
            self.links.push(PlannedLink {
                node_id: node,
                doc_id: doc,
                at_ms,
            });
        }
        Ok(())
    }
}

fn fold_note(note: Option<&str>, parts: &[String]) -> Option<String> {
    match (note, parts.is_empty()) {
        (Some(n), true) => Some(n.to_owned()),
        (Some(n), false) => Some(format!("{n} ({})", parts.join("; "))),
        (None, false) => Some(parts.join("; ")),
        (None, true) => None,
    }
}

impl Build<'_> {
    fn edges(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        let mut seen: HashSet<Uuid> = HashSet::new();
        for e in &src.edges {
            let from = self.node_ref("edges", e.id, e.src)?;
            let to = self.node_ref("edges", e.id, e.dst)?;
            let (Some(from), Some(to)) = (from, to) else {
                self.edges_dropped.bump("dropped_node");
                self.dropped_edges.insert(e.id);
                continue;
            };
            let edge_type =
                EdgeType::new(&e.type_name).map_err(|_| bad("edges", e.id, "invalid edge type"))?;
            let id = edge_id(&from, &to, &edge_type);
            if !seen.insert(id) {
                return Err(bad("edges", e.id, "duplicate edge"));
            }
            let source_doc_id = match e.source_doc {
                Some(d) => Some(
                    *self
                        .doc_ids
                        .get(&d)
                        .ok_or_else(|| bad("edges", e.id, "dangling document reference"))?,
                ),
                None => None,
            };
            let mut parts = Vec::new();
            if let Some(v) = &e.occurred_at {
                self.folded.bump("occurred_at");
                parts.push(format!("occurred {v}"));
            }
            if e.confidence != 1.0 {
                self.folded.bump("confidence");
                parts.push(format!("confidence {}", e.confidence));
            }
            if e.valid_from != e.created_date {
                self.folded.bump("valid_from");
                parts.push(format!("since {}", e.valid_from));
            }
            let note = e.note.as_deref().map(str::trim).filter(|s| !s.is_empty());
            self.edge_info.insert(
                e.id,
                EdgeInfo {
                    id,
                    ms: e.created_ms,
                    note: normalize_text(note.unwrap_or_default()),
                },
            );
            self.edges.push((
                NewEdge {
                    id,
                    src: from,
                    dst: to,
                    edge_type: edge_type.as_str().to_owned(),
                    note: fold_note(note, &parts),
                    source_doc_id,
                    at_ms: e.created_ms,
                },
                edge_type,
            ));
        }
        Ok(())
    }

    fn owner(
        &self,
        o: &SrcOriginal,
        entity: OriginalEntity,
    ) -> Result<Option<(Uuid, i64)>, MigrateError> {
        let table = "translation_originals";
        match entity {
            OriginalEntity::Node => match self.node_info.get(&o.row_id) {
                Some(n) => Ok(Some((n.id, n.ms))),
                None if self.dropped_nodes.contains(&o.row_id) => Ok(None),
                None => Err(bad(table, o.row_id, "dangling owner reference")),
            },
            _ => match self.edge_info.get(&o.row_id) {
                Some(e) => Ok(Some((e.id, e.ms))),
                None if self.dropped_edges.contains(&o.row_id) => Ok(None),
                None => Err(bad(table, o.row_id, "dangling owner reference")),
            },
        }
    }

    fn originals(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        let mut seen: HashSet<(Uuid, OriginalField)> = HashSet::new();
        let doc_ids: HashSet<i64> = src.docs.iter().map(|d| d.id).collect();
        for o in &src.originals {
            let (entity, field) = classify(o)?;
            let lang = original_lang(o)?;
            if entity == OriginalEntity::Document {
                if !doc_ids.contains(&o.row_id) {
                    return Err(bad(
                        "translation_originals",
                        o.row_id,
                        "dangling owner reference",
                    ));
                }
                continue;
            }
            let Some((id, ms)) = self.owner(o, entity)? else {
                self.originals_dropped.bump("dropped_node");
                continue;
            };
            if !seen.insert((id, field)) {
                return Err(bad("translation_originals", o.row_id, "duplicate original"));
            }
            let text = normalize_text(&o.text);
            if self.current(o.row_id, entity, field) == Some(text.as_str()) {
                self.originals_dropped.bump("same_as_current");
                continue;
            }
            if field == OriginalField::Name {
                self.original_name_alias(o.row_id, id, ms, &text);
            }
            self.originals.push(NewOriginal {
                entity_id: id,
                entity,
                field,
                lang,
                text,
                at_ms: ms,
            });
        }
        Ok(())
    }

    fn current(&self, row: i64, entity: OriginalEntity, field: OriginalField) -> Option<&str> {
        match (entity, field) {
            (OriginalEntity::Node, OriginalField::Name) => {
                self.node_info.get(&row).map(|n| n.name.as_str())
            }
            (OriginalEntity::Node, OriginalField::Summary) => {
                self.node_info.get(&row).map(|n| n.summary.as_str())
            }
            (OriginalEntity::Edge, OriginalField::Note) => {
                self.edge_info.get(&row).map(|e| e.note.as_str())
            }
            _ => None,
        }
    }

    fn original_name_alias(&mut self, row: i64, id: Uuid, ms: i64, text: &str) {
        let Some(info) = self.node_info.get_mut(&row) else {
            return;
        };
        let norm = fold(text);
        if norm != info.norm && info.folds.insert(norm.clone()) {
            self.aliases_added.bump("original_name");
            self.aliases.push(PlannedAlias {
                node_id: id,
                alias: text.to_owned(),
                norm,
                at_ms: ms,
            });
        }
    }
}

fn profile_text(p: &SrcProfile) -> Result<Option<String>, MigrateError> {
    let traits: Vec<String> = serde_json::from_str(&p.traits_json)
        .map_err(|_| bad("user_profile", 1, "traits is not a JSON string array"))?;
    let traits = traits
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    let field = |v: &Option<String>| v.as_deref().unwrap_or_default().to_owned();
    let lines = [
        ("Name", field(&p.name)),
        ("Born", field(&p.birth_date)),
        ("Birthplace", field(&p.birthplace)),
        ("Nationality", field(&p.nationality)),
        ("Traits", traits),
        ("About", field(&p.about)),
        ("Talk to me", field(&p.talk_to_me)),
    ];
    let text = lines
        .iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .map(|(label, v)| format!("{label}: {}", v.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    Ok((!text.is_empty()).then_some(text))
}

impl Build<'_> {
    fn persona(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        for s in &src.sections {
            let section = PersonaSection::from_str(&s.key)
                .ok()
                .filter(|p| *p != PersonaSection::Profile)
                .ok_or_else(|| bad("persona_sections", 0, "unknown persona section"))?;
            self.persona.push((section, normalize_text(&s.content)));
        }
        if let Some(p) = &src.profile {
            match profile_text(p)? {
                Some(text) => self.persona.push((PersonaSection::Profile, text)),
                None => self.persona_dropped.bump("empty_profile"),
            }
        }
        Ok(())
    }

    fn report(&self, src: &SourceRows) -> Result<MigrationReport, MigrateError> {
        let c = &src.counts;
        let none = Tally::default();
        let entities = vec![
            entity_count(
                "nodes",
                c.nodes,
                self.nodes.len() as u64,
                &self.nodes_dropped,
                &none,
            )?,
            entity_count(
                "node_aliases",
                c.alias_elems,
                self.aliases.len() as u64,
                &self.aliases_dropped,
                &self.aliases_added,
            )?,
            entity_count(
                "edges",
                c.edges,
                self.edges.len() as u64,
                &self.edges_dropped,
                &none,
            )?,
            entity_count(
                "documents",
                c.documents,
                self.documents.len() as u64,
                &self.docs_dropped,
                &none,
            )?,
            entity_count(
                "node_documents",
                c.links,
                self.links.len() as u64,
                &self.links_dropped,
                &none,
            )?,
            entity_count(
                "originals",
                c.originals,
                self.originals.len() as u64,
                &self.originals_dropped,
                &none,
            )?,
            entity_count(
                "persona",
                c.sections + c.profiles,
                self.persona.len() as u64,
                &self.persona_dropped,
                &none,
            )?,
            entity_count(
                "conversations",
                c.conversations,
                self.conversations.len() as u64,
                &none,
                &none,
            )?,
            entity_count("blobs", c.blobs, self.blobs.len() as u64, &none, &none)?,
            entity_count(
                "attachments",
                c.attachments,
                self.attachments.len() as u64,
                &self.attachments_dropped,
                &none,
            )?,
        ];
        let referenced: HashSet<&str> = self
            .attachments
            .iter()
            .map(|a| a.blob_sha256.as_str())
            .collect();
        let changes = entities.iter().map(|e| e.planned).sum::<u64>() + 1;
        Ok(MigrationReport {
            dry_run: true,
            entities,
            types: self.types.all(),
            folded: self.folded.all(),
            langs: self.langs.all(),
            changes,
            written: None,
            blob_bytes: self.blobs.iter().map(|b| b.blob.size as u64).sum(),
            blobs_unreferenced: self
                .blobs
                .iter()
                .filter(|b| !referenced.contains(b.blob.sha256.as_str()))
                .count() as u64,
            blob_files: None,
        })
    }
}

pub fn plan(src: SourceRows, english: &EnglishCheck) -> Result<Plan, MigrateError> {
    let mut doc_orig = HashMap::new();
    for o in &src.originals {
        if classify(o)?.0 == OriginalEntity::Document {
            doc_orig.insert(o.row_id, o);
        }
    }
    let mut b = Build::new(english);
    b.nodes(&src)?;
    b.documents(&src, &doc_orig)?;
    b.links(&src)?;
    b.edges(&src)?;
    b.originals(&src)?;
    b.persona(&src)?;
    b.blobs(&src)?;
    b.attachments(&src)?;
    b.conversations(&src)?;
    let report = b.report(&src)?;
    Ok(Plan {
        source_sha256: src.sha256,
        nodes: b.nodes,
        aliases: b.aliases,
        documents: b.documents,
        links: b.links,
        edges: b.edges,
        originals: b.originals,
        persona: b.persona,
        blobs: b.blobs,
        attachments: b.attachments,
        conversations: b.conversations,
        report,
    })
}
