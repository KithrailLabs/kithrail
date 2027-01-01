//! An owner can inspect public metadata before requesting a new comparison.
//! Hub restricts every source, license, response size and redirect. A project
//! event can never trigger this call or choose its publisher.
use super::*;

impl Runtime {
    pub(crate) async fn inspect_benchmark(
        &self,
        project: &str,
        repository: &str,
        skill: &str,
        variant: u8,
    ) -> Result<Value> {
        let skill = probes::ALL
            .into_iter()
            .find(|s| s.name() == skill)
            .context("unsupported trial skill")?;
        let v = self.access(project)?;
        let s = self.settings();
        self.trial_access(&v, &s)?;
        let grant = grants(&self.db)?
            .remove(project)
            .context("enable local trial reporting first")?;
        grant.policy.check()?;
        ensure!(
            !v.paused
                && self.db.pending(project)? == 0
                && grant.policy.share_reports
                && grant.scope == grant_scope(&v, &s, &grant.policy),
            "refresh model discovery permissions before requesting a new benchmark"
        );
        let mut hub = hub::Hub::new(grant.policy.publishers.clone(), allowed(&v, &s))?;
        let holds = self.suspended_weights(&v)?;
        let limit = u64::from(grant.policy.max_file_mib) * MIB;
        let offer = tokio::select! {
            _ = self.stop.cancelled() => bail!("node stopping"),
            result = tokio::time::timeout(Duration::from_secs(45),
                hub.inspect(repository,limit,&holds,u64::from(variant))) =>
                result.context("timed out checking license metadata")??,
        };
        let proof = offer.proof();
        let pin = proof.pin()?;
        let current = self.access(project)?;
        ensure!(
            !current.paused
                && !self.suspended_weights(&current)?.contains(&pin.sha256)
                && grants(&self.db)?.get(project) == Some(&grant)
                && grant.scope == grant_scope(&current, &self.settings(), &grant.policy),
            "model or trial authority changed"
        );
        let key = TrialKey {
            weights: pin.sha256.clone(),
            manifest: pin.manifest_sha256.clone(),
            suite: probes::suite().into(),
            skill: skill.name().into(),
        };
        let licenses: Vec<_> = proof.chain.iter().map(|t| t.license).collect();
        let sources: Vec<_> = proof
            .chain
            .iter()
            .map(|t| {
                json!({"repository":t.repository,"revision":t.revision,"license":t.license,
                  "file":t.file,"sha256":t.sha256})
            })
            .collect();
        Ok(
            json!({"id":key.id(),"key":key,"pin":pin,"licenses":licenses,
            "sources":sources,"weights_downloaded":false,"payment_authorized":false}),
        )
    }

    /// Bind the maximum charge to the actual preview. Losing a cached file
    /// cannot silently turn a zero-byte confirmation into a new download.
    pub(super) fn study_bytes(&self, c: &Consent) -> Result<u64> {
        let p = &c.project;
        ensure!(
            !self
                .suspended_weights(&self.access(p)?)?
                .contains(&c.pin.sha256),
            "model has a safety or evidence hold"
        );
        let local = ollama::LocalModels::read(&self.db)?;
        if let Some(auth) = local
            .imports
            .values()
            .find(|a| a.candidate().model.sha256 == c.pin.sha256)
        {
            let candidate = auth.candidate();
            let proof = provenance(&self.db, candidate)?;
            ensure!(
                proof.pin()? == c.pin
                    && self.model_storage(&candidate.model)?.is_file()
                    && proof
                        .chain
                        .iter()
                        .map(|e| e.license)
                        .eq(c.request.licenses.iter().copied()),
                "cached model cannot reproduce this citation"
            );
            return Ok(0);
        }
        ensure!(
            !local.models.iter().any(|m| m.sha256 == c.pin.sha256),
            "a different local authorization already covers these weights"
        );
        let history: History = self.db.local(&ledger(p))?.unwrap_or_default();
        let grant = grants(&self.db)?
            .remove(p)
            .context("trial permission changed")?;
        ensure!(
            history.hold(&grant.policy).is_none()
                && c.pin.bytes <= history.available(&grant.policy)
                && local.imports.len() < ollama::MAX_IMPORTS,
            "insufficient trial download or cache allowance"
        );
        Ok(c.pin.bytes)
    }
}

impl History {
    /// A fresh explicit authorization may commission a repeat measurement
    /// of discarded bytes. No single challenge can make a second charge.
    pub(in crate::trials) fn reserve_study_transfer(
        &mut self,
        policy: &TrialPolicy,
        proof: &Proof,
        job: &Job,
    ) -> Result<()> {
        policy.check()?;
        ensure!(
            self.study_transfer.as_ref() != Some(&job.challenge)
                && job.max_download == proof.bytes
                && job.pin == proof.pin()?
                && self.hold(policy).is_none()
                && proof.bytes <= self.available(policy),
            "the study transfer was already reserved or exceeds the authorization"
        );
        self.study_transfer = Some(job.challenge.clone());
        self.reserved_bytes += proof.bytes;
        self.seen.insert(proof.sha256.clone());
        self.record(proof, job.skill, job.incumbent);
        self.message = "The study transfer was reserved. An interrupted download remains charged and requires fresh approval.".into();
        Ok(())
    }
}
