//! A rejection can protect a project. It only affects technical history when
//! a different trusted device confirms a concrete failure. Reproductions
//! never reopen a gate, approve work or authorize settlement.
use crate::{
    Agent, Candidate, Event, Finding, Gate, Id, Map, Policy, ProjectSpec, View, digest,
    substantive, valid_hash,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObservationResult {
    Failed(Id),
    Passed,
    Inconclusive,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub original: Id,
    pub proof: Id,
    pub result: ObservationResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reproduction {
    pub event: Id,
    pub device: Id,
    pub findings: Vec<RecordedFinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordedFinding {
    pub id: Id,
    pub check: Id,
    pub finder: Id,
    pub finder_device: Id,
    pub failure: Id,
    pub observation: Observation,
    pub duplicate_of: Option<Id>,
    pub challenge: Option<Challenge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Explanation {
    pub event: Id,
    pub device: Id,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Challenge {
    pub objection: Explanation,
    pub resolution: Option<Resolution>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Resolution {
    pub decision: Explanation,
    pub uphold: bool,
}

impl RecordedFinding {
    pub fn matched(&self) -> bool {
        matches!(&self.observation.result, ObservationResult::Failed(id) if id == &self.failure)
    }
    pub fn credited(&self) -> bool {
        self.matched()
            && self.duplicate_of.is_none()
            && self
                .challenge
                .as_ref()
                .is_none_or(|c| c.resolution.as_ref().is_some_and(|r| r.uphold))
    }
}
impl Finding {
    pub(crate) fn valid_failure(&self, spec: &ProjectSpec) -> bool {
        self.failure.as_ref().is_none_or(|f| {
            !self.passed && valid_hash(f) && spec.checks.iter().any(|c| c.name == self.check)
        })
    }
}
impl Candidate {
    /// A machine witness must be distinct from both the submitters and the
    /// finder. A public project also requires separate control groups.
    pub fn independent_witness(&self, p: &Policy, agents: &Map<Agent>, node: &str) -> bool {
        self.independent(p, agents, node)
            && !self.authors.is_empty()
            && self
                .authors
                .iter()
                .all(|id| agents.get(id).is_some_and(|a| a.node != node))
            && self.failures().all(|(_, reviewer)| match reviewer {
                Some(id) => agents.get(id).is_some_and(|a| a.node != node),
                None => self.validator.as_deref().is_some_and(|v| v != node),
            })
    }
    pub fn failures(&self) -> impl Iterator<Item = (&Finding, Option<&Id>)> {
        self.findings()
            .filter(|(f, _)| !f.passed && f.failure.is_some())
    }
}

impl View {
    pub fn needs_witness(&self, c: &Candidate) -> bool {
        !self.paused
            && !self.reproductions.contains_key(&c.id)
            && c.failures().next().is_some()
            && matches!(
                c.gate(self.epoch, &self.spec),
                Gate::Failed | Gate::Rejected
            )
            && self.current(&c.id).is_ok()
    }

    /// One technical outcome per review. Unsupported objections and
    /// unconfirmed or disputed allegations supply no training label.
    pub fn review_accuracy(&self, c: &Candidate, agent: &str) -> Option<bool> {
        let vote = c.reviews.get(agent)?;
        if c.integrated() {
            return Some(vote.approve != c.reopened);
        }
        let record = self.reproductions.get(&c.id)?;
        if record
            .findings
            .iter()
            .any(|f| f.credited() && f.finder == agent)
        {
            return Some(true);
        }
        if vote.approve && record.findings.iter().any(RecordedFinding::credited) {
            return Some(false);
        }
        None
    }

    pub(crate) fn reproduce(
        &mut self,
        id: &str,
        e: &Event,
        p: &Policy,
        candidate: &str,
        observations: &[Observation],
    ) -> Result<()> {
        let c = self.current(candidate)?;
        ensure!(
            self.needs_witness(c)
                && p.execution_grant(&e.author, e.time)?.trusted
                && c.independent_witness(p, &self.agents, &e.author),
            "reproduction requires an independent trusted witness and an open failed check"
        );
        let task = &self.tasks[&c.task];
        let failures = c.failures().collect::<Vec<_>>();
        ensure!(
            observations.len() == failures.len(),
            "reproduce the complete set of eligible failures"
        );
        let mut proofs = c.findings().map(|(f, _)| &f.proof).collect::<BTreeSet<_>>();
        let mut findings = Vec::<RecordedFinding>::new();
        for (observation, (original, reviewer)) in observations.iter().zip(failures) {
            ensure!(
                observation.original == original.proof
                    && valid_hash(&observation.proof)
                    && proofs.insert(&observation.proof)
                    && !matches!(&observation.result,ObservationResult::Failed(h) if !valid_hash(h)),
                "missing, reused or misbound witness evidence"
            );
            let finder = reviewer.or(c.validator.as_ref()).context("no finder")?;
            let device = if reviewer.is_some() {
                &self
                    .agents
                    .get(finder)
                    .context("missing finder profile")?
                    .node
            } else {
                finder
            };
            let failure = original.failure.as_ref().context("no failure signature")?;
            // The same failure can be forwarded, rebased or split into any
            // number of tickets. It has one origin. Cap even variants at one
            // credited result per check per objective revision.
            let duplicate_of = self.reproductions.iter().find_map(|(key, r)| {
                let prior = &self.tasks[&self.candidates[key].task];
                r.findings
                    .iter()
                    .find(|f| {
                        f.matched()
                            && f.duplicate_of.is_none()
                            && (f.failure == *failure
                                || (prior.objective == task.objective
                                    && prior.revision == task.revision
                                    && f.check == original.check))
                    })
                    .map(|f| f.id.clone())
            });
            findings.push(RecordedFinding {
                id: digest(&("finding/v1", id, &original.proof)),
                check: original.check.clone(),
                finder: finder.clone(),
                finder_device: device.clone(),
                failure: failure.clone(),
                observation: observation.clone(),
                duplicate_of,
                challenge: None,
            });
        }
        self.reproductions.insert(
            candidate.to_owned(),
            Reproduction {
                event: id.to_owned(),
                device: e.author.clone(),
                findings,
            },
        );
        Ok(())
    }

    pub fn finding(&self, record: &str) -> Option<(&Id, &Reproduction, &RecordedFinding)> {
        self.reproductions.iter().find_map(|(key, r)| {
            r.findings
                .iter()
                .find(|f| f.id == record)
                .map(|f| (key, r, f))
        })
    }
    fn finding_mut(&mut self, record: &str) -> Result<&mut RecordedFinding> {
        self.reproductions
            .values_mut()
            .flat_map(|r| &mut r.findings)
            .find(|f| f.id == record)
            .context("unknown finding")
    }
    pub(crate) fn challenge(
        &mut self,
        id: &str,
        e: &Event,
        record: &str,
        reason: &str,
    ) -> Result<()> {
        let finding = self.finding_mut(record)?;
        ensure!(
            finding.challenge.is_none(),
            "this finding already has a challenge"
        );
        finding.challenge = Some(Challenge {
            objection: explanation(id, e, reason)?,
            resolution: None,
        });
        Ok(())
    }
    pub(crate) fn resolve(
        &mut self,
        id: &str,
        e: &Event,
        record: &str,
        challenge: &str,
        uphold: bool,
        reason: &str,
    ) -> Result<()> {
        let (_, run, f) = self.finding(record).context("unknown finding")?;
        ensure!(
            e.author != f.finder_device && e.author != run.device,
            "a participant cannot adjudicate their own finding"
        );
        let case = self
            .finding_mut(record)?
            .challenge
            .as_mut()
            .context("no challenge")?;
        ensure!(
            case.objection.event == challenge
                && case.resolution.is_none()
                && case.objection.device != e.author,
            "a different maintainer must resolve the current challenge"
        );
        case.resolution = Some(Resolution {
            decision: explanation(id, e, reason)?,
            uphold,
        });
        Ok(())
    }
}

fn explanation(id: &str, e: &Event, reason: &str) -> Result<Explanation> {
    ensure!(
        reason.len() <= 4096 && substantive(reason),
        "explain the evidence in 4096 bytes or fewer"
    );
    Ok(Explanation {
        event: id.to_owned(),
        device: e.author.clone(),
        reason: reason.to_owned(),
    })
}
