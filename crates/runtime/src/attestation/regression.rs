//! A verified veto has value even if no replacement change is ever made.
use super::*;
use kithrail_identity::Signed;

impl Runtime {
    pub(crate) fn confirm_finding(
        &self,
        project: &str,
        candidate: &str,
        contribution: &str,
        challenge: &str,
    ) -> Result<Signed<FindingObservation>> {
        let _lease = self.db.preserve();
        let before = self.db.record_ids(project)?;
        let v = self.access(project)?;
        let charter = self.db.charter(project)?;
        let c = v.candidates.get(candidate).context("unknown candidate")?;
        let task = v.tasks.get(&c.task).context("unknown task")?;
        let objective = v
            .objectives
            .get(&task.objective)
            .context("unknown objective")?;
        let brief = self.objective_brief(&v, &charter, objective)?;
        let signer = self.db.identity();
        let observer = signer.id();
        let s = v.contribution(&observer, candidate)?;
        ensure!(
            !v.paused
                && objective.planned
                && v.goal_problem(objective).is_none()
                && s.current
                && matches!(s.gate, Gate::Rejected | Gate::Failed)
                && s.repository_receipts == 0
                && c.staged.is_empty()
                && task.accepted.is_none(),
            "requires a current, unintegrated, independently rejected change"
        );
        let run = v
            .reproductions
            .get(candidate)
            .context("confirm this failure independently first")?;
        self.verify_witness(&v, c)?;
        let authors = c
            .authors
            .iter()
            .map(|agent| {
                v.agents
                    .get(agent)
                    .map(|a| a.node.clone())
                    .context("unknown author")
            })
            .collect::<Result<BTreeSet<_>>>()?
            .into_iter()
            .collect::<Vec<_>>();
        ensure!(
            !run.findings
                .iter()
                .any(|f| f.challenge.as_ref().is_some_and(|c| c.resolution.is_none())),
            "a finding is under dispute"
        );
        let mut credited = None;
        for f in run.findings.iter().filter(|f| f.credited()) {
            let role = |kind, id: &str| -> Result<(Id, Id)> {
                let participant = digest(&("contribution/participant/v1", &s.scope, id));
                let evidence = digest(&(
                    "contribution/proof/v1",
                    &s.proposal,
                    kind,
                    &participant,
                    digest(&(&run.event, f)),
                ));
                ensure!(
                    s.parts.iter().any(|p| p.kind == kind
                        && p.participant == participant
                        && p.evidence == evidence),
                    "missing contribution proof for this role"
                );
                Ok((participant, evidence))
            };
            let (finder_participant, finder_proof) =
                role(ContributionKind::FoundRegression, &f.finder)?;
            let (witness_participant, witness_proof) =
                role(ContributionKind::ReproducedRegression, &run.device)?;
            if contribution != finder_proof && contribution != witness_proof {
                continue;
            }
            ensure!(credited.is_none(), "ambiguous contribution");
            credited = Some(ConfirmedRegression {
                challenge: challenge.into(),
                work: s.work.clone(),
                proposal: s.proposal.clone(),
                evidence: s.evidence.clone(),
                authors: authors.clone(),
                failure: digest(&("observed-failure/v1", &brief.objective, &f.failure)),
                reproduction: digest(&("independent-rerun/v1", &brief.scope, &run.event, f)),
                finder: f.finder_device.clone(),
                witness: run.device.clone(),
                finder_participant,
                witness_participant,
                finder_proof,
                witness_proof,
            });
        }
        let item = FindingObservation {
            version: 1,
            observer,
            brief,
            result: credited.context("unknown or unconfirmed contribution")?,
        };
        item.validate(challenge, contribution)?;
        ensure!(
            before == self.db.record_ids(project)?
                && self.db.pending(project)? == 0
                && charter.head() == self.db.charter(project)?.head(),
            "project changed. Refresh the proof"
        );
        let signed = signer.sign(REGRESSION_DOMAIN, item);
        ensure!(
            serde_json::to_vec(&signed)?.len() <= CONTRIBUTION_LIMIT,
            "finding too large"
        );
        Ok(signed)
    }
}
