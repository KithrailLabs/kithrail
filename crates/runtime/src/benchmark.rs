//! Synthetic calibration tasks. No repository, project context or remote API.
pub(crate) mod edits;
mod idle;
pub(super) use idle::IdleTests;
pub(super) const IDLE_SCAN: &str = "idle-benchmark-scan";
pub(crate) mod review;
use super::*;
use kithrail_inference::{Benchmark, Worker, WorkerConfig};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Suite {
    General,
    Review,
    Edits,
}

/// Local evidence follows the authorized artifact, test suite and execution
/// conditions. No path, private registry reference or raw prompt is stored.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Conditions {
    model: String,
    weights_sha256: String,
    license: String,
    license_sha256: Vec<String>,
    formatter: Option<String>,
    suite: String,
    system: String,
    architecture: String,
    gpu: bool,
    threads: u16,
    max_tokens: u32,
}

impl Conditions {
    fn new(worker: &WorkerConfig, suite: &str, max_tokens: u32) -> Result<Self> {
        let spec = worker.model_spec()?;
        let import = worker.imported.as_ref().map(|proof| proof.candidate());
        Ok(Self {
            model: spec.name,
            weights_sha256: spec.sha256,
            license: spec.license,
            license_sha256: import.map(|c| c.license_sha256.clone()).unwrap_or_default(),
            formatter: import.and_then(|c| c.formatter.as_ref()).map(digest),
            suite: suite.into(),
            system: std::env::consts::OS.into(),
            architecture: std::env::consts::ARCH.into(),
            gpu: worker.gpu,
            threads: worker.threads,
            max_tokens,
        })
    }
    fn key(&self) -> String {
        format!("benchmark/{}", digest(&("local-evidence/v2", self)))
    }
    fn general(worker: &WorkerConfig) -> Result<Self> {
        Self::new(worker, Benchmark::suite(), Benchmark::OUTPUT_LIMIT)
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Measurement<T = Benchmark> {
    at: u64,
    conditions: Conditions,
    #[serde(flatten)]
    pub report: T,
}

impl Runtime {
    fn matching_measurement<T: serde::de::DeserializeOwned>(
        &self,
        conditions: &Conditions,
    ) -> Result<Option<Measurement<T>>> {
        // Ignore a legacy or incomplete score instead of disabling unrelated
        // projects. Database failures and unreadable JSON still surface.
        let stored: Option<Measurement<T>> = match self.db.local(&conditions.key()) {
            Err(error)
                if error
                    .downcast_ref::<serde_json::Error>()
                    .is_some_and(|e| e.is_data()) =>
            {
                None
            }
            other => other?,
        };
        Ok(stored.filter(|m| m.conditions == *conditions))
    }

    fn record_measurement<T: Serialize>(&self, conditions: Conditions, report: T) -> Result<()> {
        self.db.set_local(
            &conditions.key(),
            &Measurement {
                at: now(),
                conditions,
                report,
            },
        )
    }

    /// Keep the rules-based planner available if the local model failed its
    /// classification check or we cannot read its current evidence.
    pub(super) fn classification_available(&self, endpoint: &Endpoint) -> bool {
        self.measurement(endpoint).is_ok_and(|record| {
            record.is_none_or(|measurement| {
                measurement
                    .report
                    .passed
                    .iter()
                    .any(|skill| skill == "classify")
            })
        })
    }

    pub(crate) fn measurement(&self, endpoint: &Endpoint) -> Result<Option<Measurement>> {
        let Endpoint::Local { worker } = endpoint else {
            return Ok(None);
        };
        let Ok(conditions) = Conditions::general(worker) else {
            // Missing local authority must not hide unrelated dashboard data.
            return Ok(None);
        };
        Ok(self
            .matching_measurement::<Benchmark>(&conditions)?
            .filter(|m| m.report.complete()))
    }
    pub(crate) fn start_benchmark(
        self: &Arc<Self>,
        v: &View,
        id: &str,
        suite: Suite,
    ) -> Result<()> {
        self.start_measurement(v, id, suite, None)
    }

    fn start_measurement(
        self: &Arc<Self>,
        v: &View,
        id: &str,
        suite: Suite,
        idle: Option<idle::Reservation<'_>>,
    ) -> Result<()> {
        ensure!(
            !v.paused && self.db.pending(&v.project)? == 0,
            "project paused or waiting for synchronization"
        );
        let worker = self
            .state
            .lock()
            .adapters
            .get(id)
            .cloned()
            .context("worker unavailable")?;
        let binding = worker.binding();
        ensure!(
            matches!(binding.endpoint, Endpoint::Local { .. })
                && binding.projects.contains(&v.project),
            "choose a local model assigned to this project"
        );
        let automatic = idle.is_some();
        let job = Job {
            key: format!("{}/benchmark/{id}", v.project),
            project: v.project.clone(),
            agent: Some(workflow::identity(&self.db.identity().id(), binding)),
            task: None,
            spec: digest(&v.spec),
            epoch: v.epoch,
            start: now(),
            op: match suite {
                Suite::General => Operation::Benchmark {
                    review: false,
                    automatic,
                },
                Suite::Review => Operation::Benchmark {
                    review: true,
                    automatic,
                },
                Suite::Edits => Operation::BenchmarkEdits { automatic },
            },
            provider: Some(worker.clone()),
            token: self.stop.child_token(),
        };
        self.permitted(&job, v)?;
        let mut state = self.state.lock();
        ensure!(
            state.jobs.is_empty() && !state.testing_hardware(),
            "wait for the current jobs to finish"
        );
        ensure!(
            state
                .adapters
                .get(id)
                .is_some_and(|active| Arc::ptr_eq(active, &worker)),
            "model assignment changed"
        );
        let free = state
            .health
            .free_mib
            .saturating_sub(u64::from(state.settings.contribution.min_free_mib));
        ensure!(
            free >= workflow::model_memory(binding),
            "insufficient free memory for this model"
        );
        ensure!(state.fresh_reading(now()), physical::WAITING_FOR_READING);
        self.db.prepay_compute()?;
        if let Some(reservation) = idle {
            reservation.commit(&self.db, &state, &job, &worker)?;
        }
        state.jobs.insert(job.key.clone(), job.clone());
        drop(state);
        self.spawn_job(job);
        self.bump("");
        Ok(())
    }
    pub(crate) async fn run_benchmark(&self, job: &Job) -> Result<()> {
        let binding = job
            .provider
            .as_ref()
            .context("missing benchmark worker")?
            .binding();
        let Endpoint::Local { worker } = &binding.endpoint else {
            bail!("local model required")
        };
        match job.op {
            Operation::BenchmarkEdits { .. } => return self.run_edit_benchmark(job, worker).await,
            Operation::Benchmark { review: true, .. } => {
                return self.run_review_benchmark(job, worker).await;
            }
            Operation::Benchmark { review: false, .. } => {}
            _ => bail!("expected a benchmark job"),
        }
        let mut process = Worker::launch(worker, &job.token).await?;
        let result = process.benchmark(&job.token).await;
        process.stop().await;
        let report = result?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        self.record_measurement(Conditions::general(worker)?, report)?;
        self.activity(
            &job.project,
            format!("Finished local benchmark for {}", binding.model),
            false,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matching_artifacts_and_execution_conditions_influence_ranking() -> Result<()> {
        let model = kithrail_inference::catalog()?.remove(0);
        let config = WorkerConfig {
            executable: "/private-do-not-replicate/bin/worker".into(),
            weights: "/private-do-not-replicate/weights".into(),
            model: model.name.clone(),
            gpu: false,
            threads: 2,
            imported: None,
        };
        let original = Conditions::general(&config)?;
        assert_eq!(original.weights_sha256, model.sha256);
        assert_eq!(original.license, model.license);
        assert!(valid_hash(&original.suite));
        assert!(!serde_json::to_string(&original)?.contains("private-do-not-replicate"));
        let key = original.key();
        let mut changed = Conditions::general(&config)?;
        changed.weights_sha256 = "a".repeat(64);
        assert_ne!(key, changed.key());
        let mut changed = Conditions::general(&config)?;
        changed.license_sha256.push("b".repeat(64));
        assert_ne!(key, changed.key());
        let mut changed = Conditions::general(&config)?;
        changed.formatter = Some("d".repeat(64));
        assert_ne!(key, changed.key());
        let changed = Conditions::new(&config, "revised", Benchmark::OUTPUT_LIMIT)?;
        assert_ne!(key, changed.key());
        let changed = Conditions::new(&config, Benchmark::suite(), Benchmark::OUTPUT_LIMIT + 1)?;
        assert_ne!(key, changed.key());

        let dir = tempfile::tempdir()?;
        let rt = Runtime::new(
            Store::open(
                dir.path().join("data"),
                kithrail_identity::Identity::generate(),
            )?,
            dir.path().into(),
            None,
        )?;
        let check = |worker| rt.measurement(&Endpoint::Local { worker });
        assert!(check(config.clone())?.is_none());
        rt.record_measurement(
            original,
            Benchmark {
                load_ms: 6,
                peak_mib: 10,
                generated: 14,
                millis: 20,
                passed: vec!["code".into(), "tool".into(), "classify".into()],
                failed: vec!["reason".into()],
            },
        )?;
        let mut moved = config.clone();
        moved.weights = "/another/private-cache".into();
        assert_eq!(check(moved)?.unwrap().report.failed, ["reason"]);
        assert!(
            check(WorkerConfig {
                gpu: true,
                ..config.clone()
            })?
            .is_none()
        );
        assert!(
            check(WorkerConfig {
                threads: 3,
                ..config.clone()
            })?
            .is_none()
        );
        assert!(
            check(WorkerConfig {
                model: "missing".into(),
                ..config.clone()
            })?
            .is_none()
        );
        // An index entry alone cannot attribute different evidence.
        let mut report = check(config.clone())?.unwrap();
        let endpoint = Endpoint::Local {
            worker: config.clone(),
        };
        assert!(rt.classification_available(&endpoint));
        report.report.passed = vec!["code".into(), "tool".into(), "reason".into()];
        report.report.failed = vec!["classify".into()];
        rt.db.set_local(&key, &report)?;
        assert!(!rt.classification_available(&endpoint));
        report.report.failed = vec!["reason".into()];
        for incomplete in [
            vec!["code"],
            vec!["code", "tool", "unknown"],
            vec!["code", "tool", "reason"],
            vec!["code", "tool", "code"],
        ] {
            report.report.passed = incomplete.into_iter().map(str::to_owned).collect();
            rt.db.set_local(&key, &report)?;
            assert!(check(config.clone())?.is_none());
        }
        rt.db
            .set_local(&key, &json!({"at":now(),"conditions":report.conditions}))?;
        assert!(check(config.clone())?.is_none());
        report.report.passed = vec!["code".into(), "tool".into(), "classify".into()];
        report.conditions.suite = "old".into();
        rt.db.set_local(&key, &report)?;
        assert!(check(config)?.is_none());
        Ok(())
    }
}
