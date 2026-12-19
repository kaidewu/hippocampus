use serde::{Deserialize, Serialize};

pub const MAX_BLOB_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_MISSING_QUERY: usize = 1000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlobsMissingRequest {
    pub v: u8,
    pub sha256: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BlobsMissingResponse {
    pub v: u8,
    pub missing: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MarkerResponse {
    pub v: u8,
    pub present: bool,
}
