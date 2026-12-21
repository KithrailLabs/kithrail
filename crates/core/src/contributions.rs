//! Private, deterministic statements of observed work. They carry no grant,
//! claim on funds, approval or publication authority. An observer can compare
//! two snapshots without exposing project text or the contents of evidence.
use crate::{Gate, Id, View, digest, valid_hash};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

pub const CONTRIBUTION_DOMAIN: &str = "kithrail/contribution/v1";
pub const CONTRIBUTION_LIMIT: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContributionKind {
    Authored,
    ChecksPassed,
    ChecksFailed,
    Approved,
    Objected,
    Blocked,
    VisualAccepted,
    VisualRejected,
    FoundRegression,
    ReproducedRegression,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionPart {
    pub kind: ContributionKind,
    pub participant: Id,
    pub evidence: Id,
}

/// Keep declaration order stable. The signature covers this typed value in
/// the v1 identity envelope. All identifiers except the issuer are scoped.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContributionStatement {
    pub version: u16,
    pub issuer: Id,
    pub scope: Id,
    pub work: Id,
    pub proposal: Id,
    pub policy: Id,
    pub gate: Gate,
    pub current: bool,
    /// Zero for a local decision accepted without a repository merge.
    pub repository_receipts: u32,
    pub evidence: Id,
    pub parts: Vec<ContributionPart>,
}

impl ContributionStatement {
    pub fn validate(&self, issuer: &str, scope: &str) -> Result<()> {
        ensure!(
            self.version == 1 && self.issuer == issuer && self.scope == scope,
            "wrong receipt version, observer or project"
        );
        ensure!(
            [
                &self.issuer,
                &self.scope,
                &self.work,
                &self.proposal,
                &self.policy,
                &self.evidence
            ]
            .into_iter()
            .all(|v| valid_hash(v)),
            "invalid contribution identifier"
        );
        ensure!(
            !self.parts.is_empty()
                && self.parts.len() <= 512
                && self
                    .parts
                    .iter()
                    .any(|p| p.kind == ContributionKind::Authored)
                && self
                    .parts
                    .iter()
                    .all(|p| valid_hash(&p.participant) && valid_hash(&p.evidence))
                && self.parts.windows(2).all(|pair| pair[0] < pair[1]),
            "invalid or repeated contribution"
        );
        ensure!(
            self.gate != Gate::Stale || !self.current,
            "stale work cannot be current"
        );
        Ok(())
    }
}

impl View {
    pub fn contribution_scope(&self) -> Id {
        digest(&("contribution/scope/v1", &self.project))
    }

    /// Interpret the accepted local projection only. An IPC caller chooses a
    /// candidate ID but cannot supply the signer, gate, votes or evidence.
    pub fn contribution(&self, issuer: &str, candidate: &str) -> Result<ContributionStatement> {
        use ContributionKind::*;
        let c = self
            .candidates
            .get(candidate)
            .context("unknown candidate in this project")?;
        let task = self
            .tasks
            .get(&c.task)
            .context("missing task for candidate")?;
        ensure!(
            c.id == candidate && !self.project.is_empty(),
            "invalid proposal scope"
        );
        let scope = self.contribution_scope();
        let work = digest(&("contribution/work/v1", &scope, &task.id, task.revision));
        let proposal = digest(&("contribution/proposal/v1", &work, &c.id, &c.artifact));
        let policy = digest(&("contribution/policy/v1", &scope, &c.spec, c.epoch, c.risk));
        let gate = c.gate(self.epoch, &self.spec);
        let current = gate != Gate::Stale
            && !task.cancelled
            && c.round == task.round
            && self
                .objectives
                .get(&task.objective)
                .is_some_and(|o| o.revision == task.revision)
            && task.accepted.as_ref().is_none_or(|id| id == &c.id);
        let mut parts = Vec::new();
        let mut add = |kind, who: &str, proof: Id| {
            let participant = digest(&("contribution/participant/v1", &scope, who));
            let evidence = digest(&(
                "contribution/proof/v1",
                &proposal,
                kind,
                &participant,
                proof,
            ));
            parts.push(ContributionPart {
                kind,
                participant,
                evidence,
            });
        };
        for author in &c.authors {
            add(Authored, author, digest(&(&c.artifact, &c.changes)));
        }
        if let Some(validator) = &c.validator
            && !c.checks.is_empty()
        {
            let kind = if c.checks.iter().all(|check| check.passed) {
                ChecksPassed
            } else {
                ChecksFailed
            };
            add(kind, validator, digest(&c.checks));
        }
        for vote in c.reviews.values() {
            let kind = if vote.blocking {
                Blocked
            } else if vote.approve {
                Approved
            } else {
                Objected
            };
            add(kind, &vote.reviewer, digest(vote));
        }
        if let Some(visual) = &c.visual {
            add(
                if visual.approve {
                    VisualAccepted
                } else {
                    VisualRejected
                },
                &visual.author,
                digest(visual),
            );
        }
        let evidence = if let Some(run) = self.reproductions.get(candidate) {
            for record in run.findings.iter().filter(|f| f.credited()) {
                let proof = digest(&(&run.event, record));
                add(FoundRegression, &record.finder, proof.clone());
                add(ReproducedRegression, &run.device, proof);
            }
            digest(&("contribution/evidence/v1", &proposal, c, run))
        } else {
            digest(&("contribution/evidence/v1", &proposal, c))
        };
        parts.sort();
        let statement = ContributionStatement {
            version: 1,
            issuer: issuer.to_owned(),
            scope,
            work,
            proposal,
            policy,
            gate,
            current,
            repository_receipts: u32::try_from(c.receipts.len())?,
            evidence,
            parts,
        };
        statement.validate(issuer, &statement.scope)?;
        Ok(statement)
    }
}
