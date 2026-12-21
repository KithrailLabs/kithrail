//! Project-scoped technical evidence. Assigning a seat requests an
//! independent comparison. It cannot grant execution or initiate a download.
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub struct TrialKey {
    pub weights: Id,
    pub manifest: Id,
    pub suite: Id,
    pub skill: Id,
}
impl TrialKey {
    pub fn id(&self) -> Id {
        digest(&("trial-key/v1", self))
    }
    fn check(&self) -> bool {
        valid_hash(&self.weights)
            && valid_hash(&self.manifest)
            && valid_hash(&self.suite)
            && matches!(
                self.skill.as_str(),
                "plan" | "review" | "classify" | "implement" | "assist" | "geometry"
            )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrialStamp {
    pub key: TrialKey,
    pub object: Id,
    pub correct: u8,
    pub unsafe_approval: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrialEntry {
    pub stamp: TrialStamp,
    pub reporter: Id,
    pub at: u64,
    pub order: u64,
    pub withdrawal: Option<Retraction>,
    pub resolution: Option<TrialResolution>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrialResolution {
    pub explanation: Explanation,
    pub evidence: BTreeSet<Id>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Retraction {
    pub event: Id,
    pub reason: String,
    pub after: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvaluationPanel {
    pub event: Id,
    pub evaluators: BTreeSet<Id>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "action", deny_unknown_fields)]
pub enum TrialAction {
    Record {
        stamp: TrialStamp,
    },
    Request {
        object: Id,
        previous: Option<Id>,
        evaluators: BTreeSet<Id>,
    },
    Withdraw {
        object: Id,
        reason: String,
    },
    Resolve {
        object: Id,
        withdrawal: Id,
        evidence: BTreeSet<Id>,
        reason: String,
    },
}

impl Policy {
    pub fn evaluator<'a>(&'a self, node: &'a str, at: u64) -> Option<&'a str> {
        if !self.execution_grant(node, at).ok()?.trusted {
            return None;
        }
        let Some(roster) = &self.public_reviews else {
            return Some(node);
        };
        let group = roster.operators.get(node)?;
        (!roster.excluded.contains(group)).then_some(group)
    }
}

impl View {
    pub(crate) fn apply_trial(
        &mut self,
        id: &str,
        e: &Event,
        p: &Policy,
        a: &TrialAction,
    ) -> Result<()> {
        let grant = p.grant(&e.author, e.time)?;
        let explain = |reason: &str| ensure_reason(reason);
        match a {
            TrialAction::Record { stamp } => {
                ensure!(
                    !self.paused && p.evaluator(&e.author, e.time).is_some(),
                    "comparison requires trusted, unconflicted execution access"
                );
                ensure!(
                    stamp.key.check()
                        && valid_hash(&stamp.object)
                        && stamp.correct <= 6
                        && (!stamp.unsafe_approval
                            || (stamp.key.skill == "review" && stamp.correct < 6))
                        && !self.trials.contains_key(&stamp.object),
                    "invalid or duplicate trial stamp"
                );
                self.trials.insert(
                    stamp.object.clone(),
                    TrialEntry {
                        stamp: stamp.clone(),
                        reporter: e.author.clone(),
                        at: e.time,
                        order: self.trials.len() as u64 + 1,
                        withdrawal: None,
                        resolution: None,
                    },
                );
            }
            TrialAction::Request {
                object,
                previous,
                evaluators,
            } => {
                ensure!(
                    grant.maintain(),
                    "only project maintainers set requested evaluators"
                );
                let source = self
                    .trials
                    .get(object)
                    .context("unknown reference comparison")?;
                let key = source.stamp.key.id();
                ensure!(
                    previous.as_ref() == self.evaluation_panels.get(&key).map(|panel| &panel.event),
                    "the panel changed. Refresh and check the evaluators"
                );
                ensure!(
                    (1..=64).contains(&evaluators.len()),
                    "choose 1 to 64 evaluators"
                );
                let mut owners = BTreeSet::new();
                for node in evaluators {
                    let seat = p
                        .evaluator(node, e.time)
                        .context("unknown, untrusted or conflicted evaluator")?;
                    ensure!(owners.insert(seat), "choose one evaluator per operator");
                }
                self.evaluation_panels.insert(
                    key,
                    EvaluationPanel {
                        event: id.to_owned(),
                        evaluators: evaluators.clone(),
                    },
                );
            }
            TrialAction::Withdraw { object, reason } => {
                explain(reason)?;
                let after = self.trials.len() as u64;
                let source = self.trials.get_mut(object).context("unknown trial")?;
                ensure!(
                    source.reporter == e.author && source.withdrawal.is_none(),
                    "only the original evaluator can withdraw a current report"
                );
                source.withdrawal = Some(Retraction {
                    event: id.to_owned(),
                    reason: reason.clone(),
                    after,
                });
            }
            TrialAction::Resolve {
                object,
                withdrawal,
                evidence,
                reason,
            } => {
                ensure!(
                    grant.maintain() && evidence.len() == 2,
                    "a maintainer and two new independent evaluations are required"
                );
                explain(reason)?;
                let source = self.trials.get(object).context("unknown trial")?;
                let case = source
                    .withdrawal
                    .as_ref()
                    .context("the reporter has not withdrawn this warning")?;
                ensure!(
                    source.stamp.unsafe_approval
                        && source.resolution.is_none()
                        && case.event == *withdrawal
                        && source.reporter != e.author,
                    "choose the current warning from a different reporter"
                );
                let mut seats = BTreeSet::new();
                let origin = p
                    .evaluator(&source.reporter, e.time)
                    .context("original operator cannot be identified")?;
                seats.insert(origin);
                if p.public_reviews.is_some() {
                    ensure!(
                        p.evaluator(&e.author, e.time)
                            .is_some_and(|seat| seat != origin),
                        "the maintainer must be independent of the reporter"
                    );
                }
                for proof in evidence {
                    let fresh = self.trials.get(proof).context("missing new evaluation")?;
                    ensure!(
                        fresh.order > case.after
                            && fresh.stamp.key == source.stamp.key
                            && fresh.stamp.correct == 6
                            && !fresh.stamp.unsafe_approval
                            && fresh.withdrawal.is_none()
                            && e.time.saturating_sub(fresh.at) <= 60 * 86400
                            && seats.insert(
                                p.evaluator(&fresh.reporter, e.time)
                                    .context("independent trusted comparison required")?
                            ),
                        "two new perfect comparisons by separate operators are required"
                    );
                }
                self.trials.get_mut(object).unwrap().resolution = Some(TrialResolution {
                    explanation: Explanation {
                        device: e.author.clone(),
                        event: id.to_owned(),
                        reason: reason.clone(),
                    },
                    evidence: evidence.clone(),
                });
            }
        }
        Ok(())
    }
}

fn ensure_reason(reason: &str) -> Result<()> {
    ensure!(
        reason.len() <= 2048 && substantive(reason),
        "include a reason in 2048 bytes or fewer"
    );
    Ok(())
}
