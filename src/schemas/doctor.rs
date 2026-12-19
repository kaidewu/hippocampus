use serde::{Deserialize, Serialize};

use super::recall::SemanticState;
use crate::domain::PersonaSection;

pub const DOCTOR_V: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    pub v: u8,
    pub version: String,
    pub semantic: SemanticState,
    pub quick_check: bool,
    pub purge_pending: bool,
    pub losers: Vec<LoserLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoserLine {
    pub section: PersonaSection,
    pub rev: String,
    pub at_ms: i64,
    pub device: String,
    pub client: String,
}
