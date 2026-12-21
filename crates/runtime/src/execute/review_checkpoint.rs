//! An interrupted reviewer may have already finished all of its own test
//! runs. Save just the encrypted evidence references. Never cache a verdict,
//! generated text, another reviewer's work, or incomplete/failed validation.
use super::*;

const LIFETIME: u64 = 1800;

#[derive(Serialize, Deserialize)]
struct Saved {
    scope: Id,
    finished: u64,
    proofs: Vec<Id>,
}

pub(super) struct Slot {
    key: String,
    scope: Id,
    agent: Id,
}

impl Slot {
    pub(super) fn new(rt: &Runtime, job: &Job, v: &View, c: &Candidate) -> Result<Self> {
        let settings = rt.state.lock().dispatch_settings();
        let vm = settings.vm.context("no isolated guest configured")?;
        let image = kithrail_isolation::hash_path(&vm.image.join("image.json"))?;
        let helper = kithrail_isolation::hash_path(&vm.helper)?;
        let agent = job.worker()?.to_string();
        let key = format!("review-checkpoint/{}", digest(&(&v.project, &agent)));
        let scope = digest(&(
            "review checks/v1",
            env!("CARGO_PKG_VERSION"),
            &v.project,
            v.epoch,
            &c.id,
            &c.artifact,
            &agent,
            &vm,
            image,
            helper,
            rt.cargo_status(&v.project)?,
            rt.assigned(v)?,
        ));
        Ok(Self { key, scope, agent })
    }
    pub(super) fn save(&self, db: &Store, findings: &[Finding]) -> Result<()> {
        if !findings.is_empty() && findings.iter().all(|f| f.passed) {
            db.set_local(
                &self.key,
                &Saved {
                    scope: self.scope.clone(),
                    finished: now(),
                    proofs: findings.iter().map(|f| f.proof.clone()).collect(),
                },
            )?;
        }
        Ok(())
    }
    pub(super) fn clear(&self, db: &Store) {
        let _ = db.remove_local(&self.key);
    }
    pub(super) fn resume(
        &self,
        db: &Store,
        project: &str,
        spec: &ProjectSpec,
        artifact: &str,
    ) -> Option<Vec<Report>> {
        let saved = db.local::<Saved>(&self.key).ok()??;
        let elapsed = now().checked_sub(saved.finished)?;
        if saved.scope != self.scope
            || elapsed >= LIFETIME
            || saved.proofs.is_empty()
            || saved.proofs.len() != spec.checks.len()
        {
            return None;
        }
        saved
            .proofs
            .iter()
            .zip(&spec.checks)
            .map(|(proof, check)| {
                let report: Report = serde_json::from_slice(&db.get(project, proof).ok()?).ok()?;
                if report.check != check.name || report.reviewer.as_ref() != Some(&self.agent) {
                    return None;
                }
                report.verify(spec, artifact).ok()?;
                Some(report)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_same_reviewer_can_resume_complete_passing_reruns() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(
            dir.path().join("store"),
            kithrail_identity::Identity::generate(),
        )?;
        let (spec, _, _) = kithrail_project::example()?;
        let project = db.create(spec.clone())?;
        let slot = Slot {
            key: "review-checkpoint/test".into(),
            scope: "current".into(),
            agent: "reviewer".into(),
        };
        let artifact = digest(&"patch");
        let check = &spec.checks[0];
        let mut report = Report {
            version: 2,
            spec: digest(&spec),
            artifact: artifact.clone(),
            check: check.name.clone(),
            recipe: digest(check),
            status: 0,
            stdout: "tests passed".into(),
            stderr: String::new(),
            truncated: false,
            millis: 123,
            screenshot: None,
            reviewer: Some(slot.agent.clone()),
        };
        let store = |r: &Report| -> Result<()> {
            let proof = db.put(&project, &serde_json::to_vec(r)?)?;
            slot.save(
                &db,
                &[Finding {
                    failure: None,
                    passed: true,
                    proof,
                    check: r.check.clone(),
                }],
            )
        };
        let read = || slot.resume(&db, &project, &spec, &artifact);
        store(&report)?;
        assert_eq!(read().unwrap()[0].millis, 123);
        assert!(slot.resume(&db, &project, &spec, "different").is_none());
        let mut saved = db.local::<Saved>(&slot.key)?.unwrap();
        saved.finished = now() - LIFETIME;
        db.set_local(&slot.key, &saved)?;
        assert!(read().is_none());
        saved.finished = now();
        saved.scope = "old".into();
        db.set_local(&slot.key, &saved)?;
        assert!(read().is_none());
        report.reviewer = Some("other".into());
        store(&report)?;
        assert!(read().is_none());
        report.reviewer = Some(slot.agent.clone());
        report.status = 1;
        store(&report)?;
        assert!(read().is_none());
        report.status = 0;
        store(&report)?;
        slot.clear(&db);
        assert!(read().is_none());
        Ok(())
    }
}
