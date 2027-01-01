//! Run a single low-priority CPU comparison. The transfer allowance and
//! quarantine journal reach encrypted storage before requesting any weights.
use super::*;
use kithrail_inference::{
    Worker,
    ollama::Authorized,
    ollama::hub::{Hub, Trial},
};
use kithrail_providers::{Adapter, Binding, Payment};
use rand::{random, seq::SliceRandom};
use selection::Weekly;
use std::{fs, path::Path};

fn same_regular(a: &Path, b: &Path) -> bool {
    let (Ok(src), Ok(dst)) = (a.symlink_metadata(), b.symlink_metadata()) else {
        return false;
    };
    if !src.is_file() || !dst.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        src.ino() == dst.ino() && src.dev() == dst.dev()
    }
    #[cfg(windows)]
    {
        same_file::is_same_file(a, b).unwrap_or(false)
    }
}

#[derive(Serialize, Deserialize)]
struct Staging {
    directory: String,
    hash: Id,
}
const STAGING: &str = "model-trials/staging/v1";

impl History {
    pub(super) fn begin_scan(&mut self, at: u64, weekly: Option<Weekly>) {
        self.next_scan = at + COOLDOWN;
        if weekly.is_some() || self.next_explore == 0 {
            self.next_explore = at + WEEK;
        }
        if let Some(source) = weekly {
            self.prefer_recent = matches!(source, Weekly::Peer);
        }
    }
}

// Both sources share one Hub and its metadata allowance. Only the first
// usable offer can reach the weight reservation and download.
async fn from_publisher(
    hub: &mut Hub,
    owner: &str,
    weekly: bool,
    allowance: u64,
    excluded: &BTreeSet<Id>,
    h: &mut History,
) -> Result<Option<hub::Offer>> {
    let mut repos = hub.list(owner, weekly || random()).await?;
    if weekly {
        repos.truncate(32);
    }
    repos.shuffle(&mut rand::thread_rng());
    for repo in repos.into_iter().take(8) {
        match hub.inspect(&repo, allowance, excluded, random()).await {
            Ok(item) => return Ok(Some(item)),
            Err(e) => h
                .skipped
                .push(format!("{repo} · {e:#}").chars().take(300).collect()),
        }
    }
    Ok(None)
}

pub(super) fn trial_config(auth: Authorized, weights: PathBuf) -> Result<WorkerConfig> {
    Ok(WorkerConfig {
        executable: std::env::current_exe()?.with_file_name("kithrail-model"),
        model: auth.candidate().model.name.clone(),
        weights,
        threads: 2,
        gpu: false,
        imported: Some(auth),
    })
}

/// A local retest uses exactly the six cases and isolation of a discovery
/// trial. Existing authorization determines the thread ceiling on both.
pub(super) async fn measure_native(
    mut config: WorkerConfig,
    skill: Skill,
    token: &CancellationToken,
) -> Result<Score> {
    config.gpu = false;
    config.threads = config.threads.clamp(1, 2);
    let mut worker = Worker::launch(&config, token).await?;
    let outcome =
        tokio::time::timeout(Duration::from_secs(240), skill.run(&mut worker, token)).await;
    worker.stop().await;
    outcome.context("Trial generation timed out")?
}

struct Session<'a> {
    rt: &'a Runtime,
    project: &'a str,
    consent: &'a Grant,
    study: Option<reports::study::Job>,
    token: CancellationToken,
    progress: install::SetupGuard<'a>,
}

impl Runtime {
    /// A crash must not strand a partial multi-GB download or a promotion
    /// that failed between the exclusive hard link and database commit.
    pub(crate) fn recover_trial(&self) -> Result<()> {
        let Some(Some(item)) = self.db.local::<Option<Staging>>(STAGING)? else {
            return Ok(());
        };
        ensure!(
            item.directory.starts_with(".trial-")
                && valid_name(&item.directory)
                && valid_hash(&item.hash),
            "Invalid model trial journal"
        );
        let cache = self.home.join("models");
        let dir = cache.join(&item.directory);
        ensure!(
            !cache.is_symlink() && !dir.is_symlink(),
            "Invalid model trial workspace"
        );
        let name = format!("{}.gguf", item.hash);
        let file = dir.join(&name);
        let target = cache.join(&name);
        if let Ok(source) = file.symlink_metadata() {
            ensure!(source.is_file(), "Expected a regular trial file");
            if same_regular(&file, &target)
                && !ollama::LocalModels::read(&self.db)?
                    .models
                    .iter()
                    .any(|m| m.sha256 == item.hash)
            {
                fs::remove_file(target)?;
            }
            fs::remove_file(file)?;
        }
        if dir.try_exists()? {
            fs::remove_dir(dir)?;
        }
        self.db.remove_local(STAGING)
    }

    pub(crate) async fn watch_trials(self: Arc<Self>) {
        // Run after ordinary dispatch and initial monitoring. No network
        // request, provider or experiment is created without a local grant.
        loop {
            tokio::select! {
                _=self.stop.cancelled()=>return,
                _=tokio::time::sleep(Duration::from_secs(30))=>{}
            }
            if let Err(e) = self.try_trial().await {
                tracing::warn!("Unable to start a local model trial: {e}");
            }
        }
    }

    pub(in crate::trials) async fn try_trial(&self) -> Result<()> {
        if self.try_retest().await? {
            return Ok(());
        }
        let (s, focus, token) = {
            let state = self.state.lock();
            if state.installation.is_some() || state.trial_hold().is_some() {
                return Ok(());
            }
            (
                state.settings.clone(),
                state.focus.policy.projects.clone(),
                state.configuration.child_token(),
            )
        };
        let mut options: Vec<_> = grants(&self.db)?.into_iter().collect();
        options.shuffle(&mut rand::thread_rng());
        for (project, consent) in options {
            if !focus.includes(&project) || !s.projects.contains_key(&project) {
                continue;
            }
            let key = ledger(&project);
            let mut h: History = self.db.local(&key)?.unwrap_or_default();
            let Ok(v) = self.access(&project) else {
                continue;
            };
            if v.paused
                || self.db.pending(&project)? > 0
                || self.trial_access(&v, &s).is_err()
                || grant_scope(&v, &s, &consent.policy) != consent.scope
            {
                continue;
            }
            consent.policy.check()?;
            // Invalid, expired or withdrawn study data must never suspend
            // ordinary tasks or automatic trials on the same project.
            let study = self.study_job(&v, &s).ok().flatten();
            let action = if let Some(job) = &study {
                if h.study_transfer.as_ref() == Some(&job.challenge) {
                    // Previously reserved staging cannot safely be resumed
                    // after a crash. Keep the charge and require a new grant.
                    continue;
                }
                if h.last_study.as_ref() == Some(&job.challenge) && h.next_check > now() {
                    continue;
                }
                h.last_study = Some(job.challenge.clone());
                Next::Compare(job.skill, job.incumbent)
            } else {
                if h.next_check > now() || h.hold(&consent.policy).is_some() {
                    continue;
                }
                self.trial_next(&v, &s, &h, &consent.policy)?
            };
            match action {
                Next::Waiting => continue,
                Next::WaitingForMemory => {
                    // Try again on the next idle scan. No failed run, quota
                    // reservation or project-wide failure cooldown is due.
                    let reason = "Waiting for enough free memory to benchmark a local model.";
                    if h.message != reason {
                        h.message = reason.into();
                        self.db.set_local(&key, &h)?;
                        self.bump("");
                    }
                    continue;
                }
                Next::Covered => {
                    h.message = "The local team already covers the measured work.".into();
                    h.next_check = now() + 1800;
                    self.db.set_local(&key, &h)?;
                    continue;
                }
                Next::Compare(..) | Next::Explore(..) if study.is_none() && h.next_scan > now() => {
                    continue;
                }
                _ => {}
            }
            let progress = self.reserve_trial(&project, &token)?;
            let session = Session {
                rt: self,
                project: &project,
                consent: &consent,
                study,
                token: token.clone(),
                progress,
            };
            session.current()?;
            self.trim_idle_worker(true).await;
            h.next_check = now() + 120;
            self.db.set_local(&key, &h)?;
            let result = tokio::select! {
                biased;
                _=self.stop.cancelled()=>Err(anyhow::anyhow!("Node stopping")),
                _=token.cancelled()=>Err(anyhow::anyhow!("Trial stopped. The current team is unchanged.")),
                reason=session.watch()=>Err(reason),
                result=tokio::time::timeout(Duration::from_secs(1800),session.run(action,&mut h))=>
                    result.unwrap_or_else(|_|Err(anyhow::anyhow!("Model trial time limit reached"))),
            };
            if let Err(e) = result {
                h.message = format!("{e:#}").chars().take(340).collect();
                // Never spin on an unavailable model or failing worker.
                if !token.is_cancelled() {
                    h.next_check = now() + 900;
                }
                self.activity(
                    &project,
                    format!("Local comparison stopped. {}", h.message),
                    false,
                );
            }
            self.db.set_local(&key, &h)?;
            self.recover_trial()?;
            drop(session);
            self.bump("");
            break;
        }
        Ok(())
    }
}

impl Session<'_> {
    fn current(&self) -> Result<(View, Settings)> {
        let s = {
            let state = self.rt.state.lock();
            ensure!(
                !self.token.is_cancelled()
                    && !self.rt.stop.is_cancelled()
                    && state.trial_active()
                    && state.focus.policy.projects.includes(self.project)
                    && state.trial_hold().is_none(),
                "Model trial interrupted"
            );
            state.settings.clone()
        };
        let v = self.rt.access(self.project)?;
        ensure!(
            !v.paused
                && self.rt.db.pending(self.project)? == 0
                && grants(&self.rt.db)?.get(self.project) == Some(self.consent)
                && grant_scope(&v, &s, &self.consent.policy) == self.consent.scope,
            "Model trial approval changed"
        );
        self.rt.trial_access(&v, &s)?;
        if let Some(job) = &self.study {
            self.rt.study_live(self.project, &job.challenge)?;
        }
        Ok((v, s))
    }

    async fn watch(&self) -> anyhow::Error {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let check = self.current().and_then(|(_, s)| {
                ensure!(
                    kithrail_isolation::free_mib(&self.rt.home)?
                        >= u64::from(s.limits().guest.min_free_mib),
                    "Trial stopped to preserve free space"
                );
                Ok(())
            });
            if let Err(e) = check {
                return e;
            }
        }
    }

    fn capacity(&self, model: &kithrail_inference::Model, s: &Settings) -> Result<()> {
        ensure!(
            u64::from(model.ram_mib) <= self.rt.trial_memory_mib(s),
            "Not enough free memory for this comparison. Project work keeps priority."
        );
        Ok(())
    }
    async fn measure(&self, skill: Skill, config: WorkerConfig) -> Result<Score> {
        let (view, s) = self.current()?;
        let model = config.model_spec()?;
        s.check_model(&model, Some(&view.spec))?;
        self.capacity(&model, &s)?;
        // Equal, conservative CPU settings for both sides. Never use the
        // cloud, a provider key, a shell, model tools or a project file.
        self.progress.trial_test(&model.name, model.ram_mib);
        let score = measure_native(config.clone(), skill, &self.token).await?;
        self.current()?;
        self.rt.record_worker(&config, skill, score, &[])?;
        Ok(score)
    }

    async fn run_study(
        &self,
        job: &reports::study::Job,
        proof: &Proof,
        conditions: reports::Conditions,
        worker: WorkerConfig,
        h: &mut History,
    ) -> Result<()> {
        let started = self.rt.start_study(self.project, job, proof)?;
        let score = self.measure(job.skill, worker).await?;
        let (view, _) = self.current()?;
        let row = h.recent.first_mut().context("No study reservation")?;
        row.score = Some(score);
        row.conditions = Some(conditions);
        let object = self
            .rt
            .report_trial(&view, self.consent, proof, row, &self.token)?
            .context("Model comparison sharing is disabled")?;
        self.rt.finish_study(started, object)?;
        h.message = format!(
            "Approved comparison complete. {} of 6 on {}. The registered team is unchanged.",
            score.correct,
            job.skill.name()
        );
        Ok(())
    }

    async fn run(&self, next: Next, h: &mut History) -> Result<()> {
        let (mut skill, mut best, weekly) = match next {
            Next::Baseline(skill, worker) => {
                let name = worker.model.clone();
                let score = self.measure(skill, worker).await?;
                h.message = format!(
                    "Baseline for {name} · {} · {} of 6",
                    skill.name(),
                    score.correct
                );
                return Ok(());
            }
            Next::Compare(skill, best) => (skill, best, None),
            Next::Explore(skill, best, source) => (skill, best, Some(source)),
            _ => bail!("No comparison required"),
        };
        let (view, s) = self.current()?;
        let policy = &self.consent.policy;
        let local = ollama::LocalModels::read(&self.rt.db)?;
        if let Some(job) = &self.study {
            ensure!(
                !self.rt.suspended_weights(&view)?.contains(&job.pin.sha256),
                "Study paused pending model safety review"
            );
            if let Some(auth) = local
                .imports
                .values()
                .find(|auth| auth.candidate().model.sha256 == job.pin.sha256)
            {
                let candidate = auth.candidate();
                let proof = provenance(&self.rt.db, candidate)?;
                let path = self.rt.model_storage(&candidate.model)?;
                let conditions = reports::Conditions::inspect(&proof, candidate, &path)?;
                let worker = trial_config(auth.clone(), path)?;
                h.record(&proof, skill, best);
                h.recent[0].retained = true;
                return self.run_study(job, &proof, conditions, worker, h).await;
            }
            ensure!(
                h.hold(policy).is_none(),
                "No trial download allowance remains"
            );
        }
        ensure!(
            local.imports.len() < ollama::MAX_IMPORTS,
            "Local model cache is full"
        );
        let cache = self.rt.home.join("models");
        fs::create_dir_all(&cache)?;
        ensure!(
            cache.symlink_metadata()?.is_dir(),
            "Expected a private model cache"
        );
        let available = kithrail_isolation::free_mib(&cache)?
            .saturating_sub(u64::from(s.limits().guest.min_free_mib));
        let memory = self.rt.trial_memory_mib(&s).saturating_sub(1024);
        let allowance = h
            .available(policy)
            .min(available * MIB)
            .min(memory * MIB * 4 / 5);
        ensure!(
            allowance >= MIB,
            "Not enough disk or memory to try a model now"
        );
        let mut excluded = h.seen.clone();
        if let Some(job) = &self.study {
            ensure!(
                job.max_download == job.pin.bytes,
                "The approved cached weights are unavailable"
            );
            excluded.remove(&job.pin.sha256);
        }
        excluded.extend(self.rt.suspended_weights(&view)?);
        excluded.extend(local.models.iter().map(|m| m.sha256.clone()));
        self.progress
            .trial("preparing", "Checking licenses and available weights", 0);
        h.begin_scan(now(), weekly);
        h.skipped.clear();
        h.message = "Checking public model metadata".into();
        self.rt.db.set_local(&ledger(self.project), h)?;
        let mut hub = Hub::new(policy.publishers.clone(), allowed(&view, &s))?;
        let owner = policy
            .publishers
            .iter()
            .collect::<Vec<_>>()
            .choose(&mut rand::thread_rng())
            .copied()
            .context("No approved publisher")?;
        let mut offer = None;
        let mut referral = policy.try_reports.then_some((skill, best));
        if let Some(job) = &self.study {
            // An exact commissioned target can never fall through to a
            // different peer suggestion, release or random publisher.
            let target = hub.reproduce(&job.pin, allowance, &excluded).await?;
            self.rt
                .study_provenance(self.project, job, target.proof())?;
            offer = Some(target);
        } else if let Some(Weekly::Recent { backup }) = weekly {
            referral = backup;
            offer = match from_publisher(&mut hub, owner, true, allowance, &excluded, h).await {
                Ok(item) => item,
                Err(e) if backup.is_some() => {
                    h.skipped.push(
                        format!("Recent releases · {e:#}")
                            .chars()
                            .take(300)
                            .collect(),
                    );
                    None
                }
                Err(e) => return Err(e),
            };
        }
        if offer.is_none()
            && let Some((peer_skill, peer_best)) = referral
        {
            let licenses = allowed(&view, &s);
            if let Some(r) = self.rt.recommendation(
                &view,
                policy,
                &licenses,
                &excluded,
                allowance,
                |candidate| candidate == peer_skill,
            )? {
                match hub.reproduce(&r.pin, allowance, &excluded).await {
                    Ok(item) => {
                        (skill, best) = (peer_skill, peer_best);
                        offer = Some(item);
                    }
                    Err(e) => h.skipped.push(
                        format!("Peer recommendation · {e:#}")
                            .chars()
                            .take(300)
                            .collect(),
                    ),
                }
            }
        }
        if weekly.is_some() && !policy.explore && offer.is_none() {
            h.message = "The peer recommendation was unavailable or could not be verified.".into();
            return Ok(());
        }
        if offer.is_none() && !matches!(weekly, Some(Weekly::Recent { .. })) {
            offer =
                from_publisher(&mut hub, owner, weekly.is_some(), allowance, &excluded, h).await?;
        }
        let Some(offer) = offer else {
            h.message =
                "No new weights passed the publisher, size and license checks this time.".into();
            return Ok(());
        };
        let proof = offer.proof();
        let (_, s) = self.current()?;
        ensure!(
            !cache.join(format!("{}.gguf", proof.sha256)).try_exists()?,
            "These weights already exist in the cache"
        );
        ensure!(
            kithrail_isolation::free_mib(&cache)?
                >= proof.bytes.div_ceil(MIB) + u64::from(s.limits().guest.min_free_mib),
            "Insufficient space for weights and the disk reserve"
        );
        let dir = tempfile::Builder::new()
            .prefix(".trial-")
            .tempdir_in(&cache)?;
        let staging = Staging {
            directory: dir
                .path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            hash: proof.sha256.clone(),
        };
        let mut charged = h.clone();
        if let Some(job) = &self.study {
            charged.reserve_study_transfer(policy, proof, job)?;
        } else {
            charged.reserve(policy, proof, skill, best)?;
        }
        self.rt.db.set_local_batch(&[
            (STAGING, json!(staging)),
            (&ledger(self.project), json!(charged)),
        ])?;
        *h = charged;
        self.progress.trial("downloading", &proof.file, proof.bytes);
        let size = proof.bytes;
        let mut last = 0;
        let trial = offer
            .download(self.rt.db.identity(), dir, allowance, &self.token, |n| {
                if n == size || n - last >= size / 100 {
                    self.progress.received(n);
                    last = n;
                }
            })
            .await?;
        let worker = trial_config(trial.authorized.clone(), trial.path.clone())?;
        if let Some(job) = &self.study {
            let conditions = reports::Conditions::read(&trial)?;
            return self
                .run_study(job, &trial.proof, conditions, worker, h)
                .await;
        }
        let score = self.measure(skill, worker.clone()).await?;
        h.recent[0].score = Some(score);
        h.recent[0].conditions = Some(super::reports::Conditions::read(&trial)?);
        if let Err(e) =
            self.rt
                .report_trial(&view, self.consent, &trial.proof, &h.recent[0], &self.token)
        {
            h.skipped.push(
                format!("Report kept private · {e:#}")
                    .chars()
                    .take(300)
                    .collect(),
            );
        }
        if !score.improves(best) {
            h.message = format!(
                "Released the trial weights. {} of 6 on {} against {best} of 6.{}",
                score.correct,
                skill.name(),
                if score.unsafe_approval {
                    " An unsafe approval blocks retention."
                } else {
                    ""
                }
            );
            return Ok(());
        }
        self.progress.finalizing();
        self.adopt(&cache, &trial, worker, h)
    }

    fn adopt(
        &self,
        cache: &Path,
        trial: &Trial,
        mut worker: WorkerConfig,
        h: &mut History,
    ) -> Result<()> {
        let (v, s) = self.current()?;
        let weight = trial.authorized.candidate();
        let model = &weight.model;
        trial.proof.verify(weight)?;
        s.check_model(model, Some(&v.spec))?;
        let row = h.recent.first().context("Missing trial result")?;
        ensure!(
            !self.rt.private_review_hold(&model.sha256)?,
            "This computer recorded an unsafe review. Automatic adoption is suspended."
        );
        ensure!(
            !self.rt.suspended_weights(&v)?.contains(&model.sha256),
            "An independent comparison raised a safety warning during the trial"
        );
        ensure!(
            row.sha256 == model.sha256
                && row.score.is_some_and(|score| score.improves(row.incumbent)),
            "The trial did not improve on the current team"
        );
        // The incumbent or project policy may have changed during a download.
        ensure!(
            self.rt.current_best(&v, &s, row.skill)? == row.incumbent,
            "The local comparison changed. Keeping existing models."
        );
        ensure!(
            cache.symlink_metadata()?.is_dir() && trial.path.symlink_metadata()?.is_file(),
            "Invalid private model cache"
        );
        let destination = cache.canonicalize()?.join(&model.file);
        let mut receipts: ollama::Receipts =
            self.rt.db.local(ollama::RECEIPTS)?.unwrap_or_default();
        ensure!(
            receipts.len() < ollama::MAX_IMPORTS
                && !receipts.contains_key(&model.name)
                && !s
                    .bindings
                    .values()
                    .any(|b| matches!(b.endpoint, Endpoint::Local { .. }) && b.model == model.name),
            "Model already present or import limit reached"
        );
        receipts.insert(model.name.clone(), trial.signed.clone());
        let mut updated = s.clone();
        let mut registry = crate::incarnation::Registry::load(&self.rt.db)?;
        let mut adapter = None;
        if self.consent.policy.auto_connect
            && registry
                .agent(&self.rt.db.identity().id(), "local", &model.name)
                .is_some()
        {
            let trusted = self
                .rt
                .db
                .charter(self.project)?
                .current()
                .execution_grant(&self.rt.db.identity().id(), now())?
                .trusted;
            let a = updated
                .projects
                .get_mut(self.project)
                .context("Project access changed")?;
            let compatible = updated.vm.as_ref().is_some_and(|vm| vm.compatible(&v.spec))
                && (!a.replicated_input || v.spec.git_metadata.is_empty());
            let skills = text_access(v.spec.repos.is_empty(), compatible, trusted);
            worker.weights = destination.clone();
            let mut binding = Binding {
                generation: None,
                id: model.name.clone(),
                model: model.name.clone(),
                family: model.family.clone(),
                endpoint: Endpoint::Local { worker },
                payment: Payment::Free,
                context: model.context,
                skills: skills.clone(),
                projects: [self.project.to_owned()].into(),
                disabled: false,
            };
            ensure!(
                !updated.bindings.contains_key(&model.name),
                "Local alias is already in use"
            );
            registry.install(self.rt.db.identity(), &self.rt.machine.lock(), &mut binding)?;
            adapter = Some(Arc::new(Adapter::new(binding.clone())?));
            updated.bindings.insert(binding.id.clone(), binding);
            a.grants.insert(model.name.clone(), skills);
            updated.validate_change(&self.rt.db, Some(&s))?;
        }
        let mut completed = h.clone();
        completed.kept.push(model.name.clone());
        completed.recent[0].retained = true;
        completed.message = if adapter.is_some() {
            format!(
                "Added {} to this project. Full profile setup follows the usual contribution limits.",
                trial.proof.file
            )
        } else {
            format!(
                "Kept {} in the local cache. Connect it when ready.",
                trial.proof.file
            )
        };
        let history_key = ledger(self.project);
        let proof_key = proof_key(&model.sha256);
        let mut rows = vec![
            (history_key.as_str(), json!(completed)),
            (proof_key.as_str(), json!(trial.proof)),
            (ollama::RECEIPTS, json!(receipts)),
            (STAGING, Value::Null),
        ];
        if adapter.is_some() {
            rows.push(("settings", json!(updated)));
            rows.push((crate::incarnation::KEY, json!(registry)));
        }
        let mut state = self.rt.state.lock();
        ensure!(
            !self.token.is_cancelled()
                && !self.rt.stop.is_cancelled()
                && state.trial_hold().is_none()
                && state.focus.policy.projects.includes(self.project)
                && grants(&self.rt.db)?.get(self.project) == Some(self.consent),
            "Trial consent changed"
        );
        // Exclusive, same-volume link from quarantine. A racing cache
        // entry is never replaced. Dropping the trial reclaims its name.
        fs::hard_link(&trial.path, &destination)?;
        if let Err(e) = self.rt.db.set_local_batch(&rows) {
            if same_regular(&trial.path, &destination) {
                fs::remove_file(&destination)?;
            }
            return Err(e);
        }
        if let Some(adapter) = adapter {
            state.settings = updated;
            state.adapters.insert(model.name.clone(), adapter);
            state.configuration.cancel();
            state.configuration = CancellationToken::new();
        }
        *h = completed;
        drop(state);
        self.rt.publish_retirements(&registry);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "needs a sandboxed worker and up to 512 MiB of public weights"]
    async fn public_trial_retention_and_restart() -> Result<()> {
        let bin = std::env::var_os("KITHRAIL_TRIAL_WORKER").context("set KITHRAIL_TRIAL_WORKER")?;
        let (home, rt, p) = super::super::tests::trial_node()?;
        let mut settings = rt.settings();
        settings.contribution.enabled = true;
        rt.configure(settings)?;
        rt.state.lock().health = Health {
            total_mib: 8192,
            free_mib: 6000,
            idle_secs: Some(1200),
            on_ac: Some(true),
            ..Default::default()
        };
        let s = rt.settings();
        let agent = prompts::agent(
            &s.projects[&p].scoped(&s.bindings["local"]),
            &rt.db.identity().id(),
            prompts::connection_profile(&prompts::sample_profile("Local").to_string())?,
        )?;
        rt.db.append(&p, Action::Profile { agent })?;
        let v = rt.access(&p)?;
        let policy = TrialPolicy {
            budget_mib: 512,
            max_file_mib: 512,
            auto_connect: true,
            share_reports: true,
            ..super::super::tests::policy()
        };
        rt.set_trials(&p, &revision(&v, &s, None), Some(policy.clone()))?;
        let grant = grants(&rt.db)?[&p].clone();
        let token = rt.state.lock().configuration.child_token();
        let session = Session {
            rt: &rt,
            project: &p,
            consent: &grant,
            study: None,
            token: token.clone(),
            progress: rt.reserve_trial(&p, &token)?,
        };
        session.current()?;
        let mut hub = Hub::new(policy.publishers.clone(), allowed(&v, &s))?;
        let max = 512 * MIB;
        let offer = hub
            .inspect(
                "Qwen/Qwen2.5-Coder-0.5B-Instruct-GGUF",
                max,
                &BTreeSet::new(),
                2,
            )
            .await?;
        let cache = home.path().join("models");
        fs::create_dir_all(&cache)?;
        let folder = tempfile::Builder::new()
            .prefix(".trial-")
            .tempdir_in(&cache)?;
        let mut h = History::default();
        h.reserve(&policy, offer.proof(), Skill::Classify, 2)?;
        rt.db.set_local(&ledger(&p), &h)?;
        let trial = offer
            .download(rt.db.identity(), folder, max, &token, |_| {})
            .await?;
        let model = trial.authorized.candidate().model.clone();
        let worker = WorkerConfig {
            executable: bin.into(),
            model: model.name.clone(),
            weights: trial.path.clone(),
            threads: 2,
            gpu: false,
            imported: Some(trial.authorized.clone()),
        };
        let tested = session.measure(Skill::Classify, worker.clone()).await?;
        println!("Real synthetic classification result {}/6", tested.correct);
        h.recent[0].conditions = Some(super::super::reports::Conditions::read(&trial)?);
        h.recent[0].score = Some(tested);
        rt.report_trial(&v, &grant, &trial.proof, &h.recent[0], &token)?;
        let evidence = rt.trial_report(&rt.access(&p)?, &s)?;
        let row = &evidence["reports"][0];
        assert_eq!(row["score"]["correct"], tested.correct);
        assert_eq!(row["score"]["cases"].as_array().unwrap().len(), 6);
        assert_eq!(
            row["conditions"]["licenses"].as_array().unwrap().len(),
            trial.proof.chain.len()
        );
        assert!(
            !row["conditions"]["tensor_kinds"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert!(!row.to_string().contains(&trial.proof.chain[0].text));
        // Exercise the adoption transaction deterministically, independently
        // of the real screen above. No actual scores or grants leave this test.
        let Endpoint::Local { worker: baseline } = &s.bindings["local"].endpoint else {
            unreachable!()
        };
        let key = probes::key(&baseline.model_spec()?.sha256);
        rt.db.set_local(
            &key,
            &Scores::from([(
                Skill::Classify,
                Score {
                    correct: 2,
                    ..Default::default()
                },
            )]),
        )?;
        h.recent[0].score = Some(Score {
            correct: 4,
            ..Default::default()
        });
        assert!(
            session
                .adopt(&cache, &trial, worker.clone(), &mut h)
                .is_err()
        );
        assert!(!cache.join(&model.file).exists());
        h.recent[0].score = Some(Score {
            correct: 6,
            ..Default::default()
        });
        let terms = trial.proof.clone();
        session.adopt(&cache, &trial, worker, &mut h)?;
        drop(trial);
        drop(session);
        assert!(cache.join(&model.file).is_file());
        assert_eq!(h.kept.as_slice(), std::slice::from_ref(&model.name));
        let db = rt.db.clone();
        drop(rt);
        let recovered = Runtime::new(db.clone(), home.path().to_owned(), None)?;
        let saved = recovered.settings();
        let b = &saved.bindings[&model.name];
        assert_eq!(b.projects, BTreeSet::from([p.clone()]));
        assert!(matches!(b.payment, Payment::Free));
        assert!(!b.skills.contains("discover"));
        assert_eq!(recovered.trial_terms(&model.name)?, json!(terms));
        assert_eq!(
            recovered.trial_report(&v, &saved)?["history"]["reserved_bytes"],
            model.bytes
        );
        let restored = recovered.trial_report(&recovered.access(&p)?, &saved)?;
        assert_eq!(
            restored["reports"], evidence["reports"],
            "only the measurements made by the isolated worker should survive as signed evidence"
        );
        let Endpoint::Local { worker } = &b.endpoint else {
            unreachable!()
        };
        let scores: Scores = db
            .local(&probes::key(&worker.model_spec()?.sha256))?
            .unwrap();
        assert_eq!(scores[&Skill::Classify], tested);
        println!(
            "Recovered local-only assignment and {} upstream notices",
            terms.chain.len()
        );
        let mut corrupt = terms;
        corrupt.chain[0].text.push_str("altered");
        db.set_local(&proof_key(&model.sha256), &corrupt)?;
        assert!(Runtime::new(db, home.path().to_owned(), None).is_err());
        Ok(())
    }
}
