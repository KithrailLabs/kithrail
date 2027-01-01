//! A proof requires both prospective admission and independently verified
//! delivery. No owner-supplied title, amount, score or verdict enters a proof.
use super::*;

const RECEIPT: &str = "kithrail/private-reward-receipt/v1";

/// A private file for independent verification in the separately installed
/// wallet. No command, arbitrary attachment or signing material belongs here.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkHandoff {
    registration: Signed<Registration>,
    receipt: Signed<Proof>,
    observation: WorkObservation,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum WorkObservation {
    Objective(Box<Signed<ObjectiveObservation>>),
    Regression(Box<Signed<FindingObservation>>),
}

impl WorkHandoff {
    pub fn verify(&self, device: &str) -> Result<()> {
        self.registration.verify(REGISTRATION, device)?;
        self.receipt.verify(RECEIPT, device)?;
        let r = &self.registration.value;
        let p = &self.receipt.value;
        let challenge = digest(&("reward-authorization/v1", r, &p.contribution));
        let brief = match &self.observation {
            WorkObservation::Objective(o) => {
                o.verify(ATTESTATION_DOMAIN, device)?;
                let result = o
                    .value
                    .result
                    .as_ref()
                    .context("missing objective result")?;
                let task = result.tasks.iter().find(|t| {
                    t.work == p.work && t.proposal == p.candidate && t.evidence == p.evidence
                });
                let correct_role = match p.kind {
                    ContributionKind::Authored => {
                        task.is_some_and(|t| t.authors.iter().any(|a| a == device))
                    }
                    ContributionKind::Approved => task.is_some_and(|t| {
                        t.reviews.iter().any(|v| v.approved && v.device == device)
                    }),
                    ContributionKind::ChecksPassed => task.is_some_and(|t| t.verifier == device),
                    ContributionKind::FoundRegression => {
                        result.findings.iter().any(|f| f.finder == device)
                    }
                    ContributionKind::ReproducedRegression => {
                        result.findings.iter().any(|f| f.witness == device)
                    }
                    _ => false,
                };
                ensure!(
                    o.value.version == 1
                        && o.value.observer == device
                        && result.challenge == challenge
                        && correct_role
                        && !result.tasks.is_empty(),
                    "invalid objective evidence"
                );
                &o.value.brief
            }
            WorkObservation::Regression(o) => {
                o.verify(REGRESSION_DOMAIN, device)?;
                o.value.validate(&challenge, &p.contribution)?;
                let result = &o.value.result;
                let (observer, participant, part) = match p.kind {
                    ContributionKind::FoundRegression => (
                        &result.finder,
                        &result.finder_participant,
                        &result.finder_proof,
                    ),
                    ContributionKind::ReproducedRegression => (
                        &result.witness,
                        &result.witness_participant,
                        &result.witness_proof,
                    ),
                    _ => bail!("a finding cannot authorize a delivery"),
                };
                ensure!(
                    o.value.observer == device
                        && observer == device
                        && participant == &r.participant
                        && part == &p.contribution
                        && p.work == result.work
                        && p.candidate == result.proposal
                        && p.evidence == result.evidence,
                    "finding does not belong to this worker"
                );
                &o.value.brief
            }
        };
        let actor = match p.kind {
            ContributionKind::Authored | ContributionKind::Approved => r.worker == "agent",
            ContributionKind::ChecksPassed | ContributionKind::ReproducedRegression => {
                r.worker == "device"
            }
            ContributionKind::FoundRegression => matches!(r.worker.as_str(), "agent" | "device"),
            _ => false,
        };
        ensure!(
            p.version == 1
                && r.version == 1
                && actor
                && (r.worker != "device"
                    || r.participant
                        == digest(&("contribution/participant/v1", &r.project, device)))
                && p.device == device
                && r.device == device
                && p.activation == r.activation
                && p.activated_at == r.activated_at
                && p.activated_at <= p.started_at
                && p.started_at <= p.issued_at
                && p.chain_id == r.chain_id
                && p.chain_id >> 24 == 0x4b4954
                && p.chain_id & 0xffffff != 0
                && p.address == r.address
                && p.project == r.project
                && p.project == brief.scope
                && p.objective == brief.objective
                && p.worker == r.worker
                && p.node == r.node
                && p.agent == r.agent,
            "signed records do not belong to one verified contribution"
        );
        Ok(())
    }

    pub(super) fn receipt(&self) -> Result<Value> {
        Ok(serde_json::to_value(&self.receipt)?)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Admission {
    registration: Registration,
    started_at: u64,
    epoch: u64,
    spec: Id,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Proof {
    version: u16,
    chain_id: u64,
    device: Id,
    address: String,
    node: Id,
    agent: Id,
    activation: Id,
    activated_at: u64,
    started_at: u64,
    issued_at: u64,
    project: Id,
    objective: Id,
    work: Id,
    candidate: Id,
    evidence: Id,
    contribution: Id,
    kind: ContributionKind,
    worker: String,
}

fn job_key(project: &str, agent: &str, operation: &str, id: &str) -> String {
    format!(
        "private-rewards/admission/v1/{}",
        digest(&(project, agent, operation, id))
    )
}

fn part_key(
    project: &str,
    agent: &str,
    candidate: &Candidate,
    kind: ContributionKind,
) -> Result<String> {
    use ContributionKind::*;
    let (operation, id) = match kind {
        Authored => ("build", &candidate.attempt),
        Approved | Objected | Blocked => ("review", &candidate.id),
        ChecksPassed | ChecksFailed => ("validate", &candidate.id),
        FoundRegression if agent == "device" => ("validate", &candidate.id),
        FoundRegression => ("review", &candidate.id),
        ReproducedRegression => ("reproduce", &candidate.id),
        _ => bail!("this contribution is outside the registered worker's role"),
    };
    Ok(job_key(project, agent, operation, id))
}

impl Runtime {
    /// Return only local selectors for a later export. The receipt path
    /// rechecks the verified delivery and authorization after selection.
    pub(super) fn reward_parts(&self, project: &str, candidate: &str) -> Result<Value> {
        use ContributionKind::*;
        let device = self.db.identity().id();
        let view = self.access(project)?;
        let change = view
            .candidates
            .get(candidate)
            .context("unknown candidate")?;
        let statement = view.contribution(&device, candidate)?;
        let locals = view
            .agents
            .iter()
            .filter(|(_, a)| a.node == device)
            .map(|(id, _)| (id.as_str(), id.as_str()))
            .chain([("device", device.as_str())])
            .map(|(agent, subject)| {
                (
                    digest(&("contribution/participant/v1", &statement.scope, subject)),
                    agent,
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut choices = vec![];
        for part in statement.parts {
            if !matches!(
                part.kind,
                Authored | Approved | ChecksPassed | FoundRegression | ReproducedRegression
            ) {
                continue;
            }
            let Some(agent) = locals.get(&part.participant) else {
                continue;
            };
            let key = part_key(project, agent, change, part.kind)?;
            let Some(admission) = self.db.local::<Admission>(&key)? else {
                continue;
            };
            let r = admission.registration;
            if r.device != device
                || r.project != statement.scope
                || r.participant != part.participant
                || admission.epoch != view.epoch
                || admission.spec != change.spec
            {
                continue;
            }
            choices.push(
                json!({"agent":agent,"kind":part.kind,"contribution":part.evidence,
                "address":r.address,"chain_id":r.chain_id,"started_at":admission.started_at}),
            );
        }
        Ok(json!({"candidate":candidate,"parts":choices}))
    }

    #[cfg(test)]
    pub(in crate::rewards) fn admission(&self, job: &Job, v: &View, volunteer: bool) -> Result<()> {
        let _guard = self.reward_gate.lock();
        self.admit_locked(job, v, volunteer, false)
    }

    /// Called only by the dispatcher, before the first unit of work. A grant
    /// added during or after the attempt cannot create an admission record.
    fn admit_locked(&self, job: &Job, v: &View, volunteer: bool, required: bool) -> Result<()> {
        let (agent, role, id) = match &job.op {
            Operation::Implement { attempt, .. } if !v.attempts.contains_key(attempt) => {
                (job.worker()?, "build", attempt)
            }
            Operation::Review { candidate }
                if v.candidates.get(candidate).is_some_and(|c| {
                    job.agent
                        .as_ref()
                        .is_some_and(|a| !c.reviews.contains_key(a))
                }) =>
            {
                (job.worker()?, "review", candidate)
            }
            Operation::Validate { candidate }
                if v.candidates
                    .get(candidate)
                    .is_some_and(|c| c.validator.is_none()) =>
            {
                ("device", "validate", candidate)
            }
            Operation::Reproduce { candidate } if !v.reproductions.contains_key(candidate) => {
                ("device", "reproduce", candidate)
            }
            _ => return Ok(()),
        };
        let key = job_key(&job.project, agent, role, id);
        // A retry on the same proposal replaces an earlier uncommitted
        // reservation. A voluntary retry may never spend that reservation.
        let clear = || {
            if self.db.local::<Admission>(&key)?.is_some() {
                self.db.remove_local(&key)?;
            }
            Ok(())
        };
        if volunteer {
            return clear();
        }
        let session = match self.reward_session() {
            Err(error)
                if !required
                    && error
                        .downcast_ref::<serde_json::Error>()
                        .is_some_and(|e| e.is_data()) =>
            {
                // A future wallet format cannot interrupt personal work
                // or re-use the previous attempt's permission to earn.
                return clear();
            }
            result => result?,
        };
        let Some(active) = session.filter(|s| s.enabled).and_then(|s| s.active) else {
            ensure!(!required, "reward pairing has changed");
            return clear();
        };
        let Some(registration) = active.grants.get(&grant(&job.project, agent)) else {
            ensure!(!required, "worker registration has changed");
            return clear();
        };
        ensure!(
            registration.device == self.db.identity().id()
                && registration.project == v.contribution_scope()
                && registration.activation == active.pairing.challenge.hash()
                && registration.activated_at >= active.at
                && job.start <= now(),
            "reward registration changed or the local clock moved. Check this device"
        );
        if registration.activated_at > job.start {
            ensure!(!required, "registration must precede the assignment");
            return clear();
        }
        self.db.set_local(
            &key,
            &Admission {
                registration: registration.clone(),
                started_at: job.start,
                epoch: job.epoch,
                spec: job.spec.clone(),
            },
        )
    }

    pub(crate) fn record_reward_start(&self, job: &Job, v: &View) -> Result<()> {
        // Consent cannot change between the final lease check and the
        // reservation. Never downgrade a paid agreement to volunteer work.
        let state = self.state.lock();
        let _guard = self.reward_gate.lock();
        self.check_farm_job(&state, v, job)?;
        let volunteer = state.offer.is_some() || state.farm.excludes_issuance(v, job);
        let required = !volunteer && state.farm.held(v, job).is_some();
        drop(state);
        self.admit_locked(job, v, volunteer, required)
    }

    pub(super) fn export_reward_receipt(
        &self,
        project: &str,
        candidate: &str,
        agent: &str,
        kind: Option<ContributionKind>,
        part_id: Option<&str>,
    ) -> Result<WorkHandoff> {
        use ContributionKind::*;
        let who = self.db.identity();
        let device = who.id();
        let before = self.db.record_ids(project)?;
        let v = self.access(project)?;
        let c = v.candidates.get(candidate).context("unknown candidate")?;
        let task = v.tasks.get(&c.task).context("unknown task")?;
        let statement = v.contribution(&device, candidate)?;
        let actor = if agent == "device" {
            device.as_str()
        } else {
            ensure!(
                v.agents.get(agent).is_some_and(|a| a.node == device),
                "unknown or foreign worker"
            );
            agent
        };
        let participant = digest(&("contribution/participant/v1", &statement.scope, actor));
        let parts = statement
            .parts
            .iter()
            .filter(|p| {
                p.participant == participant
                    && kind.is_none_or(|k| p.kind == k)
                    && part_id.is_none_or(|which| which == p.evidence)
            })
            .collect::<Vec<_>>();
        ensure!(
            parts.len() == 1,
            "select one contribution for this worker by kind and evidence"
        );
        let part = parts[0];
        let key = part_key(project, agent, c, part.kind)?;
        let admission = self.db.local::<Admission>(&key)?.context(
            "no active registration at work admission. There are no retroactive rewards",
        )?;
        let r = admission.registration;
        let at = now();
        ensure!(
            r.device == device
                && r.project == statement.scope
                && r.participant == participant
                && r.activated_at <= admission.started_at
                && admission.started_at <= at
                && admission.epoch == v.epoch
                && c.epoch == v.epoch
                && admission.spec == c.spec,
            "the project, registration or work context has changed"
        );
        // Recompute the same manifest as the settlement-independent handoff.
        // Includes a complete objective, distinct operator groups, protected
        // check evidence, rejected blockers, verified reruns and fresh bases.
        let challenge = digest(&("reward-authorization/v1", &r, &part.evidence));
        let (attested, objective) = if matches!(part.kind, FoundRegression | ReproducedRegression)
            && task.accepted.is_none()
        {
            let finding = self.confirm_finding(project, candidate, &part.evidence, &challenge)?;
            let objective = finding.value.brief.objective.clone();
            (WorkObservation::Regression(Box::new(finding)), objective)
        } else {
            let attested: Signed<ObjectiveObservation> = serde_json::from_value(
                self.attestation(project, &task.objective, Some(challenge))?,
            )?;
            let outcome = attested
                .value
                .result
                .as_ref()
                .context("missing verified objective")?;
            match part.kind {
                Authored | Approved | ChecksPassed => {
                    ensure!(
                        statement.current
                            && outcome.tasks.iter().any(|t| t.work == statement.work
                                && t.proposal == statement.proposal
                                && t.evidence == statement.evidence),
                        "this candidate is not the verified delivery"
                    );
                }
                FoundRegression | ReproducedRegression => {
                    let run = v
                        .reproductions
                        .get(candidate)
                        .context("confirm this finding independently")?;
                    ensure!(
                        run.findings.iter().filter(|f| f.credited()).any(|f| {
                            let proof = digest(&(&run.event, f));
                            let evidence = digest(&(
                                "contribution/proof/v1",
                                &statement.proposal,
                                part.kind,
                                &participant,
                                &proof,
                            ));
                            evidence == part.evidence
                                && outcome.findings.iter().any(|observed| {
                                    observed.evidence
                                        == digest(&(
                                            "independent-rerun/v1",
                                            &statement.scope,
                                            &run.event,
                                            f,
                                        ))
                                        && observed.finder == f.finder_device
                                        && observed.witness == run.device
                                })
                        }),
                        "finding not independently credited"
                    );
                }
                _ => bail!(
                    "a negative vote or failure alone cannot earn a receipt. Select a confirmed finding"
                ),
            }
            let objective = attested.value.brief.objective.clone();
            (WorkObservation::Objective(Box::new(attested)), objective)
        };
        ensure!(
            before == self.db.record_ids(project)?
                && self.db.pending(project)? == 0
                && self.db.charter(project)?.current().epoch == v.epoch,
            "synchronize the latest evidence and try again"
        );
        let registration = who.sign(REGISTRATION, r.clone());
        let proof = Proof {
            version: 1,
            chain_id: r.chain_id,
            device,
            address: r.address,
            node: r.node,
            agent: r.agent,
            activation: r.activation,
            activated_at: r.activated_at,
            started_at: admission.started_at,
            issued_at: at,
            project: statement.scope,
            objective,
            work: statement.work,
            candidate: statement.proposal,
            evidence: statement.evidence,
            contribution: part.evidence.clone(),
            kind: part.kind,
            worker: r.worker,
        };
        // Reissuing the identical proof cannot vary the issue time or create
        // extra work. A subsequent evidence revision still needs a fresh check.
        let cache = format!(
            "private-rewards/issued/v1/{}",
            digest(&(
                &proof.activation,
                &proof.agent,
                &proof.project,
                &proof.work,
                &proof.candidate,
                &proof.evidence,
                &proof.contribution
            ))
        );
        let _serial = self.reward_gate.lock();
        let receipt = if let Some(saved) = self.db.local::<Signed<Proof>>(&cache)? {
            saved
        } else {
            let signed = who.sign(RECEIPT, proof);
            self.db.set_local(&cache, &signed)?;
            signed
        };
        let handoff = WorkHandoff {
            registration,
            receipt,
            observation: attested,
        };
        handoff.verify(&who.id())?;
        Ok(handoff)
    }
}
