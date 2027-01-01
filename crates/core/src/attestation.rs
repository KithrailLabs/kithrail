//! A private, wallet-free interchange format. Keep field order and the
//! signature domain stable. These are observations, never payment authority.
//! No repository paths, prompts, test output or account data are serialized.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const ATTESTATION_DOMAIN: &str = "kithrail/objective-observation/v1";
pub const REGRESSION_DOMAIN: &str = "kithrail/confirmed-regression/v1";
pub const ROSTER_DOMAIN: &str = "kithrail/farm-roster-owner/v1";

/// Explicit, short-lived approval of a private mapping. The owner cannot
/// authorize payments or additional review seats with this statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FarmRoster {
    pub version: u16,
    pub domain: String,
    pub brief: ObjectiveBrief,
    #[serde(deserialize_with = "unique_keys")]
    pub members: BTreeMap<String, FarmSeat>,
    pub issued_at: u64,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FarmSeat {
    pub operator: String,
    #[serde(deserialize_with = "Option::<String>::deserialize")]
    pub agent: Option<String>,
}

// Reject duplicate group and device names even if the repeated values
// happen to agree. The operator must review one unambiguous statement.
fn unique_keys<'de, D, T>(deserializer: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct MapVisitor<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for MapVisitor<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("up to 128 unique keys")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut result = BTreeMap::new();
            while let Some((k, v)) = map.next_entry()? {
                if result.len() >= 128 || result.insert(k, v).is_some() {
                    return Err(serde::de::Error::custom(
                        "duplicate key or oversized roster",
                    ));
                }
            }
            Ok(result)
        }
    }
    deserializer.deserialize_map(MapVisitor(std::marker::PhantomData))
}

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
    #[serde(deserialize_with = "unique_keys")]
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

/// Recognition for stopping a bad proposal before delivery. This domain
/// cannot be interpreted as an accepted task or a successful objective.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindingObservation {
    pub version: u16,
    pub observer: String,
    pub brief: ObjectiveBrief,
    pub result: ConfirmedRegression,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmedRegression {
    pub challenge: String,
    pub work: String,
    pub proposal: String,
    pub evidence: String,
    pub authors: Vec<String>,
    pub failure: String,
    pub reproduction: String,
    pub finder: String,
    pub witness: String,
    pub finder_participant: String,
    pub witness_participant: String,
    pub finder_proof: String,
    pub witness_proof: String,
}

impl FindingObservation {
    /// Check the role separation and exact private contribution requested.
    /// Cryptographic envelope verification is a separate, mandatory step.
    pub fn validate(&self, challenge: &str, contribution: &str) -> anyhow::Result<()> {
        use anyhow::ensure;
        use std::collections::BTreeSet;
        let r = &self.result;
        let b = &self.brief;
        let id = |s: &str| crate::valid_hash(s) && s.bytes().any(|b| b != b'0');
        ensure!(
            self.version == 1
                && b.operators.len() <= 128
                && b.operators.values().collect::<BTreeSet<_>>().len() >= 4
                && b.operators.iter().all(|(k, g)| id(k) && id(g))
                && b.operators.contains_key(&b.owner)
                && [b.owner.as_str(), &r.finder, &r.witness].contains(&self.observer.as_str())
                && [
                    &b.scope,
                    &b.objective,
                    &b.instruction,
                    &b.policy,
                    &r.challenge,
                    &r.work,
                    &r.proposal,
                    &r.evidence,
                    &r.failure,
                    &r.reproduction,
                    &r.finder_participant,
                    &r.witness_participant,
                    &r.finder_proof,
                    &r.witness_proof
                ]
                .into_iter()
                .all(|v| id(v))
                && challenge == r.challenge
                && (contribution == r.finder_proof || contribution == r.witness_proof)
                && r.finder_proof != r.witness_proof
                && r.finder_participant != r.witness_participant,
            "invalid finding or contribution binding"
        );
        let independent: BTreeSet<_> = [&b.owner, &r.finder, &r.witness]
            .into_iter()
            .filter_map(|d| b.operators.get(d))
            .collect();
        ensure!(
            independent.len() == 3
                && !r.authors.is_empty()
                && r.authors.windows(2).all(|a| a[0] < a[1])
                && r.authors.iter().all(|d| b
                    .operators
                    .get(d)
                    .is_some_and(|g| Some(g) != b.operators.get(&r.finder)
                        && Some(g) != b.operators.get(&r.witness))),
            "owner, finder and witness must be independent and authors cannot confirm their own work"
        );
        Ok(())
    }
}
