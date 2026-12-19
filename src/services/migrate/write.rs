use std::time::Instant;

mod archive;

use super::{MigrateError, Plan};
use crate::domain::change::{
    DocumentCreate, EdgeCreate, MarkerSet, NodeAddAlias, NodeCreate, NodeDocumentAdd, OriginalSet,
    PAYLOAD_V, PersonaSet,
};
use crate::domain::{AGENT_K_MARKER, Change, Hlc, marker_id, persona_id};
use crate::schemas::{MigrationReport, WrittenCounts};
use crate::services::memory::MemoryService;
use crate::storage::blob::BlobStore;
use crate::storage::{PersonaRow, TableCounts, WriteTx};

impl From<TableCounts> for WrittenCounts {
    fn from(c: TableCounts) -> Self {
        Self {
            nodes: c.nodes,
            node_aliases: c.node_aliases,
            edges: c.edges,
            documents: c.documents,
            node_documents: c.node_documents,
            originals: c.originals,
            persona: c.persona,
            conversations: c.conversations,
            blobs: c.blobs,
            attachments: c.attachments,
            changes: c.changes,
        }
    }
}

fn expected_counts(plan: &Plan) -> TableCounts {
    let n = |len: usize| len as u64;
    let rows = [
        plan.nodes.len(),
        plan.aliases.len(),
        plan.edges.len(),
        plan.documents.len(),
        plan.links.len(),
        plan.originals.len(),
        plan.persona.len(),
        plan.conversations.len(),
        plan.blobs.len(),
        plan.attachments.len(),
    ];
    TableCounts {
        nodes: n(rows[0]),
        node_aliases: n(rows[1]),
        edges: n(rows[2]),
        documents: n(rows[3]),
        node_documents: n(rows[4]),
        originals: n(rows[5]),
        persona: n(rows[6]),
        conversations: n(rows[7]),
        blobs: n(rows[8]),
        attachments: n(rows[9]),
        changes: rows.iter().map(|r| n(*r)).sum::<u64>() + 1,
    }
}

fn verify(expected: &TableCounts, actual: &TableCounts) -> Result<(), MigrateError> {
    let pairs = [
        ("nodes", expected.nodes, actual.nodes),
        ("node_aliases", expected.node_aliases, actual.node_aliases),
        ("edges", expected.edges, actual.edges),
        ("documents", expected.documents, actual.documents),
        (
            "node_documents",
            expected.node_documents,
            actual.node_documents,
        ),
        ("originals", expected.originals, actual.originals),
        ("persona", expected.persona, actual.persona),
        (
            "conversations",
            expected.conversations,
            actual.conversations,
        ),
        ("blobs", expected.blobs, actual.blobs),
        ("attachments", expected.attachments, actual.attachments),
        ("changes", expected.changes, actual.changes),
    ];
    match pairs.into_iter().find(|(_, e, a)| e != a) {
        Some((entity, expected, actual)) => Err(MigrateError::CountMismatch {
            entity,
            expected,
            actual,
        }),
        None => Ok(()),
    }
}

impl MemoryService {
    pub async fn migrate_agent_k(
        &self,
        plan: Plan,
        blobs: &BlobStore,
    ) -> Result<MigrationReport, MigrateError> {
        let started = Instant::now();
        match self.write_plan(plan, blobs).await {
            Ok(report) => {
                let w = report.written.as_ref();
                tracing::info!(
                    dry_run = false,
                    nodes = w.map_or(0, |w| w.nodes),
                    aliases = w.map_or(0, |w| w.node_aliases),
                    edges = w.map_or(0, |w| w.edges),
                    documents = w.map_or(0, |w| w.documents),
                    links = w.map_or(0, |w| w.node_documents),
                    originals = w.map_or(0, |w| w.originals),
                    persona = w.map_or(0, |w| w.persona),
                    conversations = w.map_or(0, |w| w.conversations),
                    blobs = w.map_or(0, |w| w.blobs),
                    attachments = w.map_or(0, |w| w.attachments),
                    blob_bytes = report.blob_bytes,
                    blob_files_written = report.blob_files.map_or(0, |f| f.written),
                    blob_files_existing = report.blob_files.map_or(0, |f| f.existing),
                    changes = report.changes,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "migrate agent-k"
                );
                Ok(report)
            }
            Err(e) => {
                tracing::info!(kind = e.kind(), "migrate agent-k failed");
                Err(e)
            }
        }
    }

    async fn write_plan(
        &self,
        plan: Plan,
        store: &BlobStore,
    ) -> Result<MigrationReport, MigrateError> {
        let mut tx = self.storage.begin_write().await?;
        if tx.change_exists(marker_id(AGENT_K_MARKER)).await? {
            return Err(MigrateError::AlreadyMigrated);
        }
        if tx.table_counts().await? != TableCounts::default() {
            return Err(MigrateError::TargetNotEmpty);
        }
        let files = Self::write_blob_files(&plan, store)?;
        let mut recorded = 0u64;
        self.write_graph(&mut *tx, &plan, &mut recorded).await?;
        self.write_rest(&mut *tx, &plan, &mut recorded).await?;
        self.write_archive(&mut *tx, &plan, &mut recorded).await?;
        self.write_marker(&mut *tx, &plan, &mut recorded).await?;
        let expected = expected_counts(&plan);
        let actual = tx.table_counts().await?;
        verify(&expected, &actual)?;
        if recorded != actual.changes {
            return Err(MigrateError::CountMismatch {
                entity: "changes",
                expected: recorded,
                actual: actual.changes,
            });
        }
        tx.commit().await?;
        Ok(MigrationReport {
            dry_run: false,
            written: Some(actual.into()),
            blob_files: Some(files),
            ..plan.report
        })
    }

    async fn rec(
        &self,
        tx: &mut dyn WriteTx,
        recorded: &mut u64,
        change: Change,
    ) -> Result<Hlc, MigrateError> {
        let hlc = self.record(tx, change).await?;
        *recorded += 1;
        Ok(hlc)
    }
}

impl MemoryService {
    async fn write_graph(
        &self,
        tx: &mut dyn WriteTx,
        plan: &Plan,
        n: &mut u64,
    ) -> Result<(), MigrateError> {
        for node in &plan.nodes {
            tx.insert_node(node).await?;
            let create = NodeCreate {
                v: PAYLOAD_V,
                node_type: node.node_type,
                name: node.name.clone(),
                summary: node.summary.clone(),
                created_at: node.at_ms,
            };
            self.rec(tx, n, Change::NodeCreate(node.id, create)).await?;
        }
        for a in &plan.aliases {
            if tx
                .insert_alias(a.node_id, &a.alias, &a.norm, a.at_ms)
                .await?
            {
                let add = NodeAddAlias {
                    v: PAYLOAD_V,
                    alias: a.alias.clone(),
                };
                self.rec(tx, n, Change::NodeAddAlias(a.node_id, add))
                    .await?;
            }
        }
        for d in &plan.documents {
            tx.insert_document(d).await?;
            let create = DocumentCreate {
                v: PAYLOAD_V,
                kind: d.kind,
                author: d.author,
                client: d.client.clone(),
                lang: d.lang.clone(),
                text: d.text.clone(),
                text_hash: d.text_hash.clone(),
                occurred_at: d.occurred_at.clone(),
                created_at: d.at_ms,
            };
            self.rec(tx, n, Change::DocumentCreate(d.id, create))
                .await?;
        }
        for l in &plan.links {
            if tx.link_node_document(l.node_id, l.doc_id, l.at_ms).await? {
                let add = NodeDocumentAdd {
                    v: PAYLOAD_V,
                    document_id: l.doc_id,
                };
                self.rec(tx, n, Change::NodeDocumentAdd(l.node_id, add))
                    .await?;
            }
        }
        for (e, edge_type) in &plan.edges {
            tx.insert_edge(e).await?;
            let create = EdgeCreate {
                v: PAYLOAD_V,
                src_id: e.src,
                dst_id: e.dst,
                edge_type: edge_type.clone(),
                note: e.note.clone(),
                source_doc_id: e.source_doc_id,
                created_at: e.at_ms,
            };
            self.rec(tx, n, Change::EdgeCreate(e.id, create)).await?;
        }
        Ok(())
    }

    async fn write_rest(
        &self,
        tx: &mut dyn WriteTx,
        plan: &Plan,
        n: &mut u64,
    ) -> Result<(), MigrateError> {
        for o in &plan.originals {
            tx.insert_original(o).await?;
            let set = OriginalSet {
                v: PAYLOAD_V,
                entity: o.entity,
                field: o.field,
                lang: o.lang.clone(),
                text: o.text.clone(),
                created_at: o.at_ms,
            };
            self.rec(tx, n, Change::OriginalSet(o.entity_id, set))
                .await?;
        }
        for (section, content) in &plan.persona {
            let set = PersonaSet {
                v: PAYLOAD_V,
                section: *section,
                content: content.clone(),
                client: "agent-k".to_owned(),
                base_rev: Hlc::ZERO.encode(),
            };
            let rev = self
                .rec(tx, n, Change::PersonaSet(persona_id(*section), set))
                .await?;
            tx.put_persona(&PersonaRow {
                section: *section,
                content: content.clone(),
                updated_by: "agent-k".to_owned(),
                rev,
            })
            .await?;
        }
        Ok(())
    }

    async fn write_marker(
        &self,
        tx: &mut dyn WriteTx,
        plan: &Plan,
        n: &mut u64,
    ) -> Result<(), MigrateError> {
        let marker = MarkerSet {
            v: PAYLOAD_V,
            name: AGENT_K_MARKER.to_owned(),
            source_sha256: plan.source_sha256.clone(),
        };
        let id = marker_id(AGENT_K_MARKER);
        self.rec(tx, n, Change::MarkerSet(id, marker)).await?;
        Ok(())
    }
}
