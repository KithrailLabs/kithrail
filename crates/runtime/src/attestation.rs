//! Optional private observations of a whole objective. The daemon never
//! accepts a caller-supplied outcome, beneficiary, budget or signing key.
use super::*;
use kithrail_identity::Signed;
use std::collections::{BTreeMap, BTreeSet};
mod regression;
mod roster;

impl Runtime {
    pub(super) fn attestation(
        &self,
        project: &str,
        objective: &str,
        challenge: Option<Id>,
    ) -> Result<Value> {
        self.attestation_for_listing(project, objective, challenge, None)
    }

    pub(super) fn attestation_for_listing(
        &self,
        project: &str,
        objective: &str,
        challenge: Option<Id>,
        listing: Option<&Signed<PublicTaskListing>>,
    ) -> Result<Value> {
        let guard = self.db.preserve();
        let before = self.db.record_ids(project)?;
        let v = self.access(project)?;
        let charter = self.db.charter(project)?;
        let objective = v.objectives.get(objective).context("unknown objective")?;
        let identity = self.db.identity();
        let signer = identity.id();
        let at = now();
        let author = listing
            .map(|signed| {
                PublicTaskListing::delivery_author(
                    signed,
                    &v,
                    &charter,
                    objective,
                    challenge.is_some(),
                    at,
                )
            })
            .transpose()?;
        let brief = self.observation_brief(&v, &charter, objective, author.zip(listing), at)?;
        let result = if let Some(challenge) = challenge {
            ensure!(
                valid_hash(&challenge) && challenge != "0".repeat(64),
                "provide the exact request fingerprint"
            );
            ensure!(
                !v.paused && objective.planned && v.goal_problem(objective).is_none(),
                "objective paused, incomplete or superseded"
            );
            let result = self.observed_result(&v, objective, &brief, challenge)?;
            if let Some(author) = author {
                ensure!(
                    matches!(result.tasks.as_slice(), [t] if t.status == Delivery::Integrated
                        && t.authors.as_slice() == std::slice::from_ref(author))
                        && result
                            .findings
                            .iter()
                            .all(|f| &f.finder != author && &f.witness != author),
                    "the public operator can attest only their adopted implementation"
                );
            }
            Some(result)
        } else {
            ensure!(
                signer == brief.owner,
                "the project owner issues the original brief"
            );
            None
        };
        if let Some(author) = author {
            charter.current().execution_grant(author, now())?;
        }
        ensure!(
            before == self.db.record_ids(project)?
                && self.db.pending(project)? == 0
                && charter.head() == self.db.charter(project)?.head(),
            "the project changed during verification. Refresh the proof"
        );
        let signed = identity.sign(
            ATTESTATION_DOMAIN,
            ObjectiveObservation {
                version: 1,
                observer: signer,
                brief,
                result,
            },
        );
        drop(guard);
        ensure!(
            serde_json::to_vec(&signed)?.len() <= CONTRIBUTION_LIMIT,
            "too many tasks for a single private observation"
        );
        Ok(serde_json::to_value(signed)?)
    }

    pub(crate) fn objective_brief(
        &self,
        v: &View,
        charter: &kithrail_identity::Charter,
        objective: &Objective,
    ) -> Result<ObjectiveBrief> {
        self.observation_brief(v, charter, objective, None, now())
    }

    fn observation_brief(
        &self,
        v: &View,
        charter: &kithrail_identity::Charter,
        objective: &Objective,
        public: Option<(&Id, &Signed<PublicTaskListing>)>,
        at: u64,
    ) -> Result<ObjectiveBrief> {
        let p = charter.current();
        ensure!(
            v.epoch == p.epoch && self.db.pending(&v.project)? == 0,
            "synchronize missing events and policies first"
        );
        let roster = p
            .public_reviews
            .as_ref()
            .context("set independent operator groups before requesting objective observations")?;
        let mut operators = roster
            .operators
            .iter()
            .filter(|(node, _)| p.evaluator(node, at).is_some())
            .map(|(node, operator)| (node.clone(), operator.clone()))
            .collect::<BTreeMap<_, _>>();
        ensure!(
            operators.contains_key(&p.owner)
                && operators.len() <= 128
                && operators.values().collect::<BTreeSet<_>>().len() >= 4,
            "include the owner and at least four independent trusted operators, up to 128 devices"
        );
        // The public author is an additional, non-voting observer. They
        // cannot satisfy any of the four required trusted operator groups.
        if let Some((author, _)) = public {
            let group = roster
                .operators
                .get(author)
                .context("missing public author group")?;
            ensure!(
                operators.len() < 128
                    && !roster.excluded.contains(group)
                    && !operators.values().any(|trusted| trusted == group)
                    && !operators.contains_key(author),
                "public author requires a separate active operator group"
            );
            operators.insert(author.clone(), group.clone());
        }
        ensure!(
            operators.contains_key(&self.db.identity().id()),
            "observer is outside the approved operator roster"
        );
        let scope = v.contribution_scope();
        let origin = v
            .publication_order
            .first()
            .and_then(|id| v.candidates.get(id))
            .map(|c| c.spec.clone())
            .unwrap_or_else(|| digest(&v.spec));
        Ok(ObjectiveBrief {
            owner: p.owner.clone(),
            objective: digest(&("objective/v1", &scope, &objective.id)),
            instruction: digest(&(
                "instruction/v1",
                &scope,
                &objective.id,
                objective.revision,
                &objective.title,
                v.goals.get(&objective.id),
            )),
            policy: match public {
                Some((_, listing)) => {
                    digest(&("kithrail/public-delivery/v1", &scope, listing.hash()))
                }
                None => digest(&("policy/v1", &scope, charter.head(), &origin)),
            },
            scope,
            operators,
        })
    }

    fn observed_result(
        &self,
        v: &View,
        objective: &Objective,
        brief: &ObjectiveBrief,
        challenge: Id,
    ) -> Result<VerifiedObjective> {
        let mut tasks = vec![];
        let mut findings = vec![];
        let signer = self.db.identity().id();
        let group = |device: &str| {
            brief
                .operators
                .get(device)
                .context("a participant lacks an active independent operator group")
        };
        let node = |agent: &str| {
            v.agents
                .get(agent)
                .map(|a| a.node.clone())
                .context("unknown agent")
        };
        let relevant =
            |task: &Task| task.objective == objective.id && task.revision == objective.revision;
        for t in v.tasks.values().filter(|t| relevant(t)) {
            ensure!(
                tasks.len() < 128 && !t.cancelled && t.question.is_none(),
                "cancelled, blocked or oversized objective"
            );
            let c = t
                .accepted
                .as_ref()
                .and_then(|id| v.candidates.get(id))
                .or_else(|| v.winner(&t.id))
                .context("a task has no current candidate")?;
            let statement = v.contribution(&signer, &c.id)?;
            ensure!(
                statement.current
                    && c.epoch == v.epoch
                    && c.round == t.round
                    && c.task == t.id
                    && (c.integrated() || c.staged.is_empty()),
                "stale or partially published result"
            );
            let status = match statement.gate {
                Gate::Approved => Delivery::VerifiedProposal,
                Gate::Adopted | Gate::Published if c.changes.is_empty() => {
                    Delivery::AcceptedDocument
                }
                Gate::Adopted | Gate::Published => {
                    c.integration_revisions()?;
                    Delivery::Integrated
                }
                _ => bail!("mandatory checks or approvals outstanding"),
            };
            self.inspect_result(v, c)?;
            let authors = c
                .authors
                .iter()
                .map(|a| node(a))
                .collect::<Result<BTreeSet<_>>>()?;
            ensure!(!authors.is_empty(), "missing author");
            let mut seats = authors
                .iter()
                .map(|id| group(id))
                .collect::<Result<BTreeSet<_>>>()?;
            let verifier = c.validator.clone().context("no independent validator")?;
            ensure!(
                seats.insert(group(&verifier)?),
                "a contributor also validated the change"
            );
            let mut reviews = vec![];
            for vote in c.reviews.values() {
                let device = node(&vote.reviewer)?;
                ensure!(
                    !vote.blocking && seats.insert(group(&device)?),
                    "blocking finding or conflicting reviewer"
                );
                reviews.push(ObservedReview {
                    device,
                    approved: vote.approve,
                    weight: vote.weight,
                });
            }
            let yes = reviews.iter().filter(|v| v.approved).count();
            ensure!(
                yes >= 2 && 3 * yes >= 2 * reviews.len(),
                "insufficient independent approvals"
            );
            reviews.sort_unstable_by(|a, b| a.device.cmp(&b.device));
            tasks.push(VerifiedTask {
                work: statement.work,
                proposal: statement.proposal,
                evidence: statement.evidence,
                status,
                authors: authors.into_iter().collect(),
                verifier,
                reviews,
            });
        }
        ensure!(!tasks.is_empty(), "no deliverables for this objective");
        // A proposal from one task cannot stand in for validation of
        // several uncombined repository changes.
        ensure!(
            tasks.len() == 1 || tasks.iter().all(|t| t.status != Delivery::VerifiedProposal),
            "verify the combined result before attesting a multi-task objective"
        );
        for (id, run) in &v.reproductions {
            let c = v
                .candidates
                .get(id)
                .context("unknown reproduced candidate")?;
            if !v.tasks.get(&c.task).is_some_and(relevant) {
                continue;
            }
            self.verify_witness(v, c)?;
            for f in &run.findings {
                ensure!(
                    !f.challenge.as_ref().is_some_and(|c| c.resolution.is_none()),
                    "a finding is under dispute"
                );
                if !f.credited() {
                    continue;
                }
                ensure!(
                    group(&f.finder_device)? != group(&run.device)?
                        && c.authors.iter().all(|a| v
                            .agents
                            .get(a)
                            .and_then(|a| brief.operators.get(&a.node))
                            .is_some_and(|g| Some(g) != brief.operators.get(&run.device)
                                && Some(g) != brief.operators.get(&f.finder_device))),
                    "finding, submission and reproduction require different operators"
                );
                findings.push(VerifiedFinding {
                    failure: digest(&("observed-failure/v1", &brief.objective, &f.failure)),
                    evidence: digest(&("independent-rerun/v1", &brief.scope, &run.event, f)),
                    finder: f.finder_device.clone(),
                    witness: run.device.clone(),
                });
            }
        }
        tasks.sort_unstable_by(|a, b| a.work.cmp(&b.work));
        findings.sort_unstable_by(|a, b| a.failure.cmp(&b.failure));
        Ok(VerifiedObjective {
            challenge,
            tasks,
            findings,
        })
    }
}
