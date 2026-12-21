//! A private, wallet-free interchange format. Keep field order and the
//! signature domain stable. These are observations, never payment authority.
//! No repository paths, prompts, test output or account data are serialized.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const ATTESTATION_DOMAIN: &str = "kithrail/objective-observation/v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectiveObservation {
    pub version: u16,
    pub observer: String,
    pub brief: ObjectiveBrief,
    pub result: Option<VerifiedObjective>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectiveBrief {
    pub owner: String,
    pub scope: String,
    /// Stable even across a split, a new attempt or steering.
    pub objective: String,
    /// Any material change to the instruction, project or grants voids a brief.
    pub instruction: String,
    pub policy: String,
    /// Public device keys to project-scoped, owner-declared operator groups.
    pub operators: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifiedObjective {
    /// Binds observations to one request without any issuer signing arbitrary data.
    pub challenge: String,
    pub tasks: Vec<VerifiedTask>,
    pub findings: Vec<VerifiedFinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifiedTask {
    pub work: String,
    pub proposal: String,
    pub evidence: String,
    pub status: Delivery,
    pub authors: Vec<String>,
    pub verifier: String,
    pub reviews: Vec<ObservedReview>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    VerifiedProposal,
    Integrated,
    AcceptedDocument,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedReview {
    pub device: String,
    pub approved: bool,
    pub weight: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifiedFinding {
    pub failure: String,
    pub evidence: String,
    pub finder: String,
    pub witness: String,
}
