//! One synthetic issue under the public review policy. Four temporary
//! identities simulate four operators. They do not prove physical separation.
use super::*;
use crate::independence::ReviewGroups;
use crate::tests::exchange;
use kithrail_identity::Signed;

pub(super) fn configure(peers: &[Arc<Runtime>], project: &str) -> Result<()> {
    ensure!(peers.len() == 4, "expected four temporary devices");
    let owner = &peers[0];
    owner.db.append(project, Action::Pause { paused: true })?;
    let roster = || ReviewGroups::Independent {
        groups: peers.iter().map(|p| vec![p.db.identity().id()]).collect(),
        exclude: vec![],
    };
    let preview = owner.review_groups(project, Some(roster()), None)?;
    ensure!(
        preview["ready"] == true && preview["eligible_operators"] == 4,
        "review policy cannot be applied"
    );
    let approval = preview["approval"]
        .as_str()
        .context("policy confirmation")?;
    owner.review_groups(project, Some(roster()), Some(approval.into()))?;
    let charter = owner.db.charter(project)?;
    let state = owner.db.view(project)?.publisher_state(charter.current());
    owner
        .db
        .designate_publisher(project, &state, owner.db.identity().id(), true)?;
    owner.db.append(project, Action::Pause { paused: false })?;
    Ok(())
}

pub(super) struct Observation {
    objective: Id,
    brief: ObjectiveBrief,
    challenge: Id,
    directory: Option<PathBuf>,
    enrollment: Option<Enrollment>,
}

fn verify(data: &Value, peer: &Runtime) -> Result<ObjectiveObservation> {
    let signed: Signed<ObjectiveObservation> = serde_json::from_value(data.clone())?;
    let device = peer.db.identity().id();
    signed.verify(ATTESTATION_DOMAIN, &device)?;
    ensure!(
        signed.value.version == 1 && signed.value.observer == device,
        "unexpected observer"
    );
    Ok(signed.value)
}

impl Observation {
    pub(super) async fn begin(
        rt: &Runtime,
        project: &str,
        external: bool,
        enrollment: Option<Enrollment>,
    ) -> Result<Self> {
        let view = rt.db.view(project)?;
        ensure!(
            view.objectives.len() == 1 && view.tasks.is_empty(),
            "must start before planning"
        );
        let objective = view.objectives.keys().next().unwrap().clone();
        let request = rt.attestation(project, &objective, None)?;
        let initial = verify(&request, rt)?;
        ensure!(
            initial.result.is_none() && initial.brief.operators.len() == 4,
            "invalid brief"
        );
        let directory = external.then(exchange::directory).transpose()?;
        ensure!(!(external && enrollment.is_some()), "ambiguous exchange");
        let challenge = if let Some(enrolled) = &enrollment {
            enrolled.wallet.write("farm-brief.json", &request)?;
            enrolled.wallet.commission(rt, project, &objective)?;
            enrolled.wallet.challenge()?
        } else if let Some(dir) = &directory {
            exchange::write(dir, "brief.json", &request)?;
            exchange::signal(dir, "request").await?
        } else {
            digest(&("fixture-only", &initial.brief))
        };
        ensure!(
            valid_hash(&challenge) && challenge != "0".repeat(64),
            "invalid test challenge"
        );
        ensure!(
            rt.attestation(project, &objective, Some(challenge.clone()))
                .is_err(),
            "an unplanned issue supplied a result"
        );
        Ok(Self {
            objective,
            brief: initial.brief,
            challenge,
            directory,
            enrollment,
        })
    }

    pub(super) fn proposal(&self, peers: &[Arc<Runtime>], v: &View, c: &Candidate) -> Result<bool> {
        ensure!(
            peers[0].test_publisher.get().is_none() && c.staged.is_empty() && !c.integrated(),
            "publisher was available during proposal collection"
        );
        for peer in peers {
            let local = peer.db.view(&v.project)?;
            let Some(candidate) = local.candidates.get(&c.id) else {
                return Ok(false);
            };
            if candidate.gate(local.epoch, &local.spec) != Gate::Approved
                || peer.db.pending(&v.project)? != 0
                || !workflow::Inputs::local(&peer.db, &local)?.candidate(&local, candidate)
            {
                return Ok(false);
            }
        }
        self.record(peers, v, c, Delivery::VerifiedProposal)?;
        Ok(true)
    }

    pub(super) fn record(
        &self,
        peers: &[Arc<Runtime>],
        v: &View,
        c: &Candidate,
        status: Delivery,
    ) -> Result<()> {
        let prefix = match status {
            Delivery::VerifiedProposal => "proposal-",
            Delivery::Integrated => "",
            Delivery::AcceptedDocument => bail!("expected a repository change"),
        };
        ensure!(
            v.tasks[&c.task].objective == self.objective && v.objectives.len() == 1,
            "publication must cover only the selected issue"
        );
        let expected_reviewers = peers[2..]
            .iter()
            .map(|peer| peer.db.identity().id())
            .collect::<BTreeSet<_>>();
        let mut claims = vec![];
        let mut agreed = None;
        for peer in peers {
            let claim =
                peer.attestation(&v.project, &self.objective, Some(self.challenge.clone()))?;
            let signed = verify(&claim, peer)?;
            ensure!(
                signed.brief == self.brief,
                "publication invalidated the original brief"
            );
            let result = signed.result.context("missing observed result")?;
            ensure!(
                result.challenge == self.challenge
                    && result.tasks.len() == 1
                    && result.findings.is_empty(),
                "unexpected task or finding"
            );
            let task = &result.tasks[0];
            ensure!(
                task.status == status
                    && task.authors == [self.brief.owner.clone()]
                    && task.verifier == peers[1].db.identity().id()
                    && task.reviews.len() == 2
                    && task.reviews.iter().all(|r| r.approved)
                    && task
                        .reviews
                        .iter()
                        .map(|r| r.device.clone())
                        .collect::<BTreeSet<_>>()
                        == expected_reviewers,
                "the author, validator or independent reviewers changed"
            );
            ensure!(
                agreed.get_or_insert_with(|| result.clone()) == &result,
                "signed observations disagree"
            );
            claims.push(claim);
        }
        if let Some(enrolled) = &self.enrollment {
            for (index, claim) in claims[1..].iter().enumerate() {
                enrolled
                    .wallet
                    .write(&format!("farm-{prefix}peer-{index}.json"), claim)?;
            }
            enrolled
                .wallet
                .write(&format!("farm-{prefix}owner.json"), &claims[0])?;
        }
        if let Some(dir) = &self.directory {
            // The owner file is the ready signal. Write it last.
            for (index, claim) in claims[1..].iter().enumerate() {
                exchange::write(dir, &format!("{prefix}peer-{index}.json"), claim)?;
            }
            exchange::write(dir, &format!("{prefix}owner.json"), &claims[0])?;
        }
        println!(
            "Four simulated operators signed the same {status:?} result against the original issue brief."
        );
        Ok(())
    }
}

/// Only a role-scoped signed observation crosses to the private farm trial.
/// The test has no wallet key, RPC endpoint, financial balance or network client.
pub(super) struct Enrollment {
    wallet: crate::rewards::tests::WalletFixture,
    author: Id,
}
impl Enrollment {
    pub(super) async fn prepare(rt: &Arc<Runtime>, project: &str, model: &str) -> Result<Self> {
        let wallet = crate::rewards::tests::WalletFixture::pair(rt)?;
        let settings = rt.settings();
        let b = settings
            .bindings
            .get(model)
            .context("missing local author")?;
        let author = workflow::identity(&rt.db.identity().id(), b);
        let monitor = tokio::spawn(rt.clone().monitor());
        // Drive the normal connection scheduler while there are no objectives.
        // Starting the continuous loop now would race the grant and issue.
        let introductions = tokio::time::timeout(Duration::from_secs(1800), async {
            let start = std::time::Instant::now();
            let mut next = 0;
            loop {
                let v = rt.db.view(project)?;
                ensure!(
                    v.tasks.is_empty() && v.objectives.is_empty(),
                    "premature assignment"
                );
                if v.agents.get(&author).is_some_and(|agent| {
                    agent.model == model
                        && agent.capabilities.contains("implement")
                        && crate::prompts::full_name(&agent.profile.name)
                }) && rt.state.lock().jobs.is_empty()
                {
                    return Ok::<(), anyhow::Error>(());
                }
                rt.dispatch()?;
                let elapsed = start.elapsed().as_secs();
                if elapsed >= next {
                    let status = rt
                        .control(Control::Status {
                            project: Some(project.into()),
                            focus: None,
                        })
                        .await?;
                    let jobs = status["jobs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|j| j["label"].as_str())
                        .collect::<Vec<_>>();
                    println!(
                        "Onboarding at {elapsed}s, {} profiles, jobs {jobs:?}, hold {}.",
                        v.agents.len(),
                        status["blocked"]
                    );
                    let state=rt.state.lock();
                    let failures=state.feed.iter().filter(|item|item.error).count();
                    if failures>0 {println!("Retained {failures} local onboarding failures.");}
                    if failures>=5 {
                        // This controlled fixture supplies no personal accounts
                        // or private projects. Keep prompts out of diagnostics.
                        bail!("repeated local onboarding failures, inspect isolated profile and worker preconditions");
                    }
                    next = elapsed + 30;
                }
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
        })
        .await;
        monitor.abort();
        let _ = monitor.await;
        introductions.context("model did not introduce itself before the test deadline")??;
        let registration = rt.rewards(RewardRequest::Registration {
            project: project.to_owned(),
            agent: author.clone(),
        })?;
        ensure!(
            registration["value"]["worker"] == "agent",
            "identity is not a persistent model"
        );
        wallet.write("farm-registration.json", &registration)?;
        println!(
            "Real local model introduced. Prospective author consent established before the issue."
        );
        Ok(Self { wallet, author })
    }
}
impl Observation {
    pub(super) async fn finish_farming(
        &self,
        rt: &Arc<Runtime>,
        project: &str,
        c: &Candidate,
        proofs: &BTreeSet<&Id>,
    ) -> Result<()> {
        let Some(Enrollment { wallet, author }) = &self.enrollment else {
            return Ok(());
        };
        ensure!(
            c.integrated() && proofs.len() == 3,
            "incomplete integration"
        );
        let handoff = rt.rewards(RewardRequest::Handoff {
            project: project.to_owned(),
            candidate: c.id.clone(),
            agent: author.clone(),
            kind: Some(ContributionKind::Authored),
            contribution: None,
            acknowledge_private: true,
        })?;
        let verified: WorkHandoff = serde_json::from_value(handoff.clone())?;
        verified.verify(&rt.db.identity().id())?;
        // Only this synthetic pilot exports its controlled mutation reports.
        // The farm panel independently checks each report before voting.
        let mut checks = Vec::new();
        for object in proofs {
            let evidence = rt
                .control(Control::Evidence {
                    project: project.to_owned(),
                    object: (*object).clone(),
                    inspect: true,
                })
                .await?;
            let report = &evidence["report"];
            checks
                .push(json!({"proof":object,"stdout":report["stdout"],"status":report["status"]}));
        }
        wallet.write(
            "guest-checks.json",
            &json!({"checks":checks,"merge":c.receipts[0].merge}),
        )?;
        wallet.write("handoff.json", &handoff)?;
        Ok(())
    }
}
