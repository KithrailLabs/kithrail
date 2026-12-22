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
    pub(super) async fn begin(rt: &Runtime, project: &str, external: bool) -> Result<Self> {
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
        let challenge = if let Some(dir) = &directory {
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
