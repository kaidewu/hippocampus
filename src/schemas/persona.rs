use rmcp::schemars;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::PersonaSection;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePersonaInput {
    /// identity, ideology_values, tastes_likes, dislikes_boundaries or communication_patterns.
    pub section: String,
    /// Full new Spanish text of the section, max 1,500 chars. Replaces the stored text.
    pub content: String,
    /// The section's `rev` from `brief` or `read`.
    pub base_rev: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BriefSection {
    pub section: PersonaSection,
    pub rev: String,
    pub content: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BriefTerm {
    pub name: String,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BriefSelf {
    pub handle: String,
    pub name: String,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BriefThread {
    pub handle: String,
    pub name: String,
    pub last_news: String,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BriefOutput {
    pub profile: Option<String>,
    pub self_node: Option<BriefSelf>,
    pub sections: Vec<BriefSection>,
    pub terms: Vec<BriefTerm>,
    /// Open threads, newest news first.
    pub threads: Vec<BriefThread>,
    pub nodes: u64,
    pub docs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaPage {
    pub section: PersonaSection,
    pub rev: String,
    pub content: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LivingSection {
    pub section: PersonaSection,
    pub content: Option<String>,
    pub updated_by: Option<String>,
    pub updated_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LivingPersona {
    pub sections: Vec<LivingSection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PersonaOutcome {
    Written {
        section: PersonaSection,
        rev: String,
    },
    Unchanged {
        section: PersonaSection,
        rev: String,
    },
    Conflict {
        section: PersonaSection,
        base_rev: String,
        rev: String,
        content: Option<String>,
    },
}
