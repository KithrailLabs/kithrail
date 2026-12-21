//! Synthetic calibration tasks. No repository, project context or remote API.
pub(crate) mod review;
use super::*;
use kithrail_inference::{Benchmark, Worker, WorkerConfig};

#[derive(Serialize, Deserialize)]
pub(crate) struct Measurement {
    pub at: u64,
    #[serde(flatten)]
    pub report: Benchmark,
}
fn key(worker: &WorkerConfig) -> String {
    format!(
        "benchmark/{}",
        digest(&("local-probe/v1", &worker.model, worker.gpu, worker.threads))
    )
}
impl Runtime {
    pub(crate) fn measurement(&self, endpoint: &Endpoint) -> Result<Option<Measurement>> {
        let Endpoint::Local { worker } = endpoint else {
            return Ok(None);
        };
        self.db.local(&key(worker))
    }
    pub(crate) fn start_benchmark(
        self: &Arc<Self>,
        v: &View,
        id: &str,
        review: bool,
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
        let job = Job {
            key: format!("{}/benchmark/{id}", v.project),
            project: v.project.clone(),
            agent: Some(workflow::identity(&self.db.identity().id(), binding)),
            task: None,
            spec: digest(&v.spec),
            epoch: v.epoch,
            start: now(),
            op: Operation::Benchmark { review },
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
        state.jobs.insert(job.key.clone(), job.clone());
        drop(state);
        self.spawn_job(job);
        self.bump("");
        Ok(())
    }
    pub(crate) async fn run_benchmark(&self, job: &Job, review: bool) -> Result<()> {
        let binding = job
            .provider
            .as_ref()
            .context("missing benchmark worker")?
            .binding();
        let Endpoint::Local { worker } = &binding.endpoint else {
            bail!("local model required")
        };
        if review {
            return self.run_review_benchmark(job, worker).await;
        }
        let mut process = Worker::launch(worker, &job.token).await?;
        let result = process.benchmark(&job.token).await;
        process.stop().await;
        let report = result?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        self.db
            .set_local(&key(worker), &Measurement { at: now(), report })?;
        self.activity(
            &job.project,
            format!("Finished local benchmark for {}", binding.model),
            false,
        );
        Ok(())
    }
}
