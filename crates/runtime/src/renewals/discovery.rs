//! One local outcome per project. Persist only fixed reason codes, the
//! current revision and time. A rejected response never becomes a project
//! note, diagnostic, log message or prompt for a different agent.
use super::*;
use crate::prompts::{Opportunity, rules};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    NoGap,
    Malformed,
    InsufficientEvidence,
    UnknownReference,
    OutsidePolicy,
    Rejected,
    Interrupted,
}

impl Outcome {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::NoGap => "The model found no new high-value work in the current direction.",
            Self::Malformed => "The model returned a maintenance proposal in the wrong format.",
            Self::InsufficientEvidence => {
                "The proposal did not give a usable title and enough evidence."
            }
            Self::UnknownReference => {
                "The proposal did not cite a supplied file or an available passage from the project vision."
            }
            Self::OutsidePolicy => "The proposal exceeds the routine maintenance permission.",
            Self::Rejected => {
                "The project rejected the suggestion. Check existing work, permissions and current direction."
            }
            Self::Interrupted => {
                "The computer could not save the suggestion. Check storage and project permissions. This did not count against the model."
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    at: u64,
    basis: Id,
    outcome: Outcome,
}

fn key(p: &str) -> String {
    format!("maintenance-attempt/v1/{p}")
}

impl Runtime {
    pub(crate) fn record_discovery(&self, p: &str, basis: &str, outcome: Outcome) -> Result<()> {
        self.discovery_end(p, basis, outcome, None)
    }
    pub(crate) fn failed_discovery(
        &self,
        v: &View,
        basis: &str,
        outcome: Outcome,
        first: Option<&kithrail_providers::Binding>,
    ) -> Result<()> {
        let allowed = first.and_then(|binding| self.alternatives(v, basis, binding, outcome));
        self.discovery_end(&v.project, basis, outcome, allowed)
    }
    fn discovery_end(
        &self,
        p: &str,
        basis: &str,
        outcome: Outcome,
        allowed: Option<alternate::Alternate>,
    ) -> Result<()> {
        self.db.set_local_batch(&[
            (&workflow::discovery_key(p), json!(basis)),
            (&alternate::key(p), serde_json::to_value(allowed)?),
            (
                &key(p),
                serde_json::to_value(Record {
                    at: now(),
                    basis: basis.into(),
                    outcome,
                })?,
            ),
        ])
    }

    pub(super) fn discovery_result(&self, p: &str, basis: &str) -> Result<Option<Value>> {
        Ok(self
            .db
            .local::<Record>(&key(p))?
            .filter(|record| record.basis == basis)
            .map(|record| {
                json!({
                    "outcome":record.outcome,"at":record.at,"message":record.outcome.message()
                })
            }))
    }
}

pub(crate) fn validate(
    reply: &str,
    vision: &str,
    request: &Prompt,
    supplied: impl Fn(&str) -> bool,
) -> std::result::Result<Opportunity, Outcome> {
    let p: Opportunity = serde_json::from_str(reply).map_err(|_| Outcome::Malformed)?;
    let title = p.title.trim();
    let reference = p.reference.trim();
    let evidence = p.evidence.trim();
    if title.is_empty() && reference.is_empty() && evidence.is_empty() {
        return Err(Outcome::NoGap);
    }
    // Policy refusals are terminal even when this response also lacks a
    // usable reference or sufficient evidence. Never try another model
    // to recover a suggestion outside the approved maintenance scope.
    if rules(title).risk != Risk::Routine || minimum_risk(evidence) != Risk::Routine {
        return Err(Outcome::OutsidePolicy);
    }
    if !substantive(title)
        || title.len() > 256
        || !substantive(evidence)
        || !(32..=4096).contains(&evidence.len())
    {
        return Err(Outcome::InsufficientEvidence);
    }
    // Provider-native schema constraints are optional. Verify the offered
    // source list locally even when the provider ignores the decoder schema.
    let allowed = request
        .schema
        .as_ref()
        .and_then(|s| s["properties"]["reference"]["enum"].as_array());
    if reference.is_empty()
        || reference.len() > 1024
        || allowed.is_some_and(|choices| !choices.iter().any(|s| s.as_str() == Some(reference)))
        || !(substantive(reference) && vision.contains(reference) || supplied(reference))
    {
        return Err(Outcome::UnknownReference);
    }
    Ok(Opportunity {
        title: title.into(),
        reference: reference.into(),
        evidence: evidence.into(),
    })
}

#[test]
fn local_decisions_reject_unsupported_inputs_without_repeating_model_text() {
    const GUIDE: &str = "Describe the library lending procedure for new readers.";
    let fixture = json!({
        "title":"Write a guide to borrowing books",
        "reference":GUIDE,
        "evidence":"No short introduction exists. Check the guide against the borrowing procedure."
    });
    let software = crate::prompts::discover(&json!({"repositories":[{"name":"book"}]}), &[]);
    let check = |object: Value| {
        validate(&object.to_string(), GUIDE, &software, |p| {
            p == "book/guide.md"
        })
        .err()
    };
    let closed = crate::prompts::discover(&json!({"repositories":[],"vision":GUIDE}), &[GUIDE]);
    assert_eq!(
        validate(&fixture.to_string(), GUIDE, &closed, |_| false).err(),
        Some(Outcome::UnknownReference)
    );
    assert_eq!(check(fixture.clone()), None);
    assert_eq!(
        check(json!({"title":"","reference":"","evidence":""})),
        Some(Outcome::NoGap)
    );
    assert_eq!(
        check(json!({"title":"run_this_private_command"})),
        Some(Outcome::Malformed)
    );
    for (field, value, expected) in [
        ("title", "---", Outcome::InsufficientEvidence),
        ("reference", "book/new.md", Outcome::UnknownReference),
        (
            "reference",
            "The lending procedure for new readers.",
            Outcome::UnknownReference,
        ),
        ("evidence", "Please do it.", Outcome::InsufficientEvidence),
        ("title", "Share a new release", Outcome::OutsidePolicy),
        (
            "evidence",
            "Request extra spending for a cover image",
            Outcome::OutsidePolicy,
        ),
    ] {
        let mut sample = fixture.clone();
        sample[field] = json!(value);
        assert_eq!(check(sample), Some(expected));
        assert!(!expected.message().contains(value));
    }
    let mut from_file = fixture;
    from_file["reference"] = json!("book/guide.md");
    assert_eq!(check(from_file), None);
    assert_eq!(
        check(json!({"title":"Share a new release","reference":"","evidence":""})),
        Some(Outcome::OutsidePolicy)
    );
}
