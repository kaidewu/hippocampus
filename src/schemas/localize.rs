use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalizeField {
    Name,
    Summary,
    Note,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalizeEdit {
    pub field: LocalizeField,
    /// Node id for names and summaries, edge id for notes.
    pub id: Uuid,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct LocalizeReport {
    pub dry_run: bool,
    pub changed: u32,
    pub unchanged: u32,
    /// Input lines whose new name another node of the same type already has.
    pub collisions: Vec<usize>,
}
