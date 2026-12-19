use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReasonCount {
    pub reason: String,
    pub n: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EntityCount {
    pub entity: &'static str,
    pub source: u64,
    pub planned: u64,
    pub dropped: Vec<ReasonCount>,
    pub added: Vec<ReasonCount>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WrittenCounts {
    pub nodes: u64,
    pub node_aliases: u64,
    pub edges: u64,
    pub documents: u64,
    pub node_documents: u64,
    pub originals: u64,
    pub persona: u64,
    pub conversations: u64,
    pub blobs: u64,
    pub attachments: u64,
    pub changes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BlobFiles {
    pub written: u64,
    pub existing: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MigrationReport {
    pub dry_run: bool,
    pub entities: Vec<EntityCount>,
    pub types: Vec<ReasonCount>,
    pub folded: Vec<ReasonCount>,
    pub langs: Vec<ReasonCount>,
    pub changes: u64,
    pub written: Option<WrittenCounts>,
    pub blob_bytes: u64,
    pub blobs_unreferenced: u64,
    pub blob_files: Option<BlobFiles>,
}
