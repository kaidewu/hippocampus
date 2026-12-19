use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{EvalCategory, Metrics};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub card: String,
    pub category: EvalCategory,
    pub target: String,
    pub lang: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect_nodes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetFile {
    pub seed: u64,
    pub cards: Vec<Card>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Pending,
    Ok,
    Edited,
    Rejected,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRow {
    pub id: String,
    pub category: EvalCategory,
    pub status: ReviewStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewFile {
    pub rows: Vec<ReviewRow>,
}

impl TargetFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, yaml_serde::Error> {
        yaml_serde::from_slice(bytes)
    }
}

impl ReviewFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, yaml_serde::Error> {
        yaml_serde::from_slice(bytes)
    }
}

pub const SWEEP_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamSet {
    pub w_fts: f64,
    pub w_graph: f64,
    pub w_recency: f64,
    pub half_life_days: f64,
    pub floor: f64,
    pub hop_decay: f64,
    pub seed_top: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepRule {
    HoldoutGain,
    BootstrapLower,
    CategoryGuard,
    MixedNoLoss,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct JSet {
    pub train: f64,
    pub holdout: f64,
    pub all: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change<T> {
    pub before: T,
    pub after: T,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinLoss {
    pub wins: u32,
    pub losses: u32,
    pub ties: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SweepReport {
    pub v: u8,
    pub as_of_ms: i64,
    pub split_seed: u64,
    pub train_queries: u32,
    pub holdout_queries: u32,
    pub default: ParamSet,
    pub candidate: ParamSet,
    pub selected: ParamSet,
    pub accepted: bool,
    pub failed: Vec<SweepRule>,
    pub j: Change<JSet>,
    pub candidate_j: JSet,
    pub bootstrap_lower: f64,
    pub overall: Change<Metrics>,
    pub by_category: BTreeMap<EvalCategory, Change<Metrics>>,
    pub by_lang: BTreeMap<String, Change<Metrics>>,
    pub win_loss: WinLoss,
    pub win_loss_by_category: BTreeMap<EvalCategory, WinLoss>,
}
