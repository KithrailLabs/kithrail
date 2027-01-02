//! A user-requested environment check runs only the project's pinned recipes.
//! Its local transcript is diagnostic and can never approve a candidate.
use super::*;
use kithrail_isolation::{Report, Session};

#[derive(Serialize, Deserialize)]
pub(crate) struct Baseline {
    // Distinguish even identical retries within the same clock tick.
    #[serde(default)]
    run: Option<Id>,
    spec: Id,
    epoch: u64,
    started: u64,
    finished: u64,
    passed: bool,
    failure: Option<String>,
    checks: Vec<CheckSummary>,
    #[serde(default)]
    sources: Option<Sources>,
    /// Present until every check and the private VM shutdown have finished.
    /// Older completed baselines did not carry checkpoint or budget data.
    #[serde(default)]
    phase: Option<String>,
    #[serde(default)]
    transfer: Option<Transfer>,
}
#[derive(Serialize, Deserialize)]
struct Transfer {
    used: u64,
    limit: u64,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Sources {
    layered: bool,
    requested: usize,
    files: usize,
    transferred: u64,
    bytes: u64,
}
#[derive(Serialize, Deserialize)]
pub(crate) struct CheckSummary {
    name: String,
    status: i32,
    millis: u64,
    passed: bool,
    output: String,
    problem: Option<String>,
    #[serde(default)]
    transfer_bytes: Option<u64>,
}

// Cargo and other tools can send several KiB of progress to stderr after
// writing the entire test result to stdout. Let each nonempty stream retain
// up to half the preview and give unused space to the longer one. Verification
// always uses the original report, independent of this local display limit.
fn preview(stdout: &str, stderr: &str) -> String {
    const MAX: usize = 4096;
    const OMITTED: &str = "[earlier output omitted]\n";
    fn tail(text: &str, budget: usize) -> String {
        if text.len() <= budget {
            return text.into();
        }
        // Each clipped stream has at least half of the available space.
        let start = text.ceil_char_boundary(text.len() - (budget - OMITTED.len()));
        format!("{OMITTED}{}", &text[start..])
    }

    let out = stdout.trim();
    let err = stderr.trim();
    if out.is_empty() || err.is_empty() {
        return tail(if out.is_empty() { err } else { out }, MAX);
    }
    if out.len() + err.len() < MAX {
        return format!("{out}\n{err}");
    }
    let divider = "\n[stderr]\n";
    let space = MAX - divider.len();
    let first = out
        .len()
        .min((space / 2).max(space.saturating_sub(err.len())));
    let out = tail(out, first);
    let err = tail(err, space - out.len());
    format!("{out}{divider}{err}")
}

impl Baseline {
    /// A baseline is a local observation only. Never use its bounded preview
    /// as evidence for a candidate. Omit mixed streams and partial results.
    pub(crate) fn reading(&self, target: &Target) -> Option<Value> {
        if !self.passed || self.failure.is_some() || self.phase.is_some() || self.finished == 0 {
            return None;
        }
        let check = self
            .checks
            .iter()
            .find(|c| c.name == target.check && c.passed)?;
        let text = check.output.trim();
        if text.len() > 48 || !text.parse::<f64>().is_ok_and(f64::is_finite) {
            return None;
        }
        Some(json!({"check":target.check,"value":text,"at":self.finished}))
    }
    /// Only a complete, current failing run can be the starting point for
    /// a new objective. This token stays in the local control plane.
    pub(crate) fn draft_key(&self, v: &View) -> Option<Id> {
        (self.phase.is_none()
            && self.failure.is_none()
            && !self.passed
            && self.spec == digest(&v.spec)
            && self.epoch == v.epoch
            && self.checks.iter().any(|c| !c.passed)
            && v.spec
                .checks
                .iter()
                .map(|c| &c.name)
                .eq(self.checks.iter().map(|c| &c.name)))
        .then(|| digest(&(&v.project, self)))
    }

    fn begin(job: &Job) -> Self {
        Self {
            run: Some(id()),
            spec: job.spec.clone(),
            epoch: job.epoch,
            started: job.start,
            finished: job.start,
            passed: false,
            failure: None,
            checks: vec![],
            sources: None,
            phase: Some("preparing the private VM".into()),
            transfer: None,
        }
    }

    fn checkpoint(&mut self, rt: &Runtime, job: &Job) -> Result<()> {
        self.finished = now();
        rt.db.set_local(&format!("baseline/{}", job.project), self)
    }

    fn measure(
        &mut self,
        session: &Session,
        limit: u64,
        tree: &kithrail_project::Tree,
        loaded: bool,
    ) {
        self.transfer = Some(Transfer {
            used: limit.saturating_sub(session.remaining_transfer()),
            limit,
        });
        let stats = session.source_stats();
        if loaded || stats.is_some() {
            let (files, bytes) = (tree.files.len(), tree.total);
            let (requested, transferred) = stats.unwrap_or((files, bytes));
            self.sources = Some(Sources {
                layered: stats.is_some(),
                requested,
                files,
                transferred,
                bytes,
            });
        }
    }

    fn append(&mut self, spec: &ProjectSpec, r: Report, transfer_bytes: u64) {
        let problem = r.verify(spec, &self.spec).err().map(|e| e.to_string());
        let output = preview(&r.stdout, &r.stderr);
        self.checks.push(CheckSummary {
            name: r.check,
            status: r.status,
            millis: r.millis,
            passed: problem.is_none(),
            problem,
            output,
            transfer_bytes: Some(transfer_bytes),
        });
    }

    fn finish(&mut self, spec: &ProjectSpec) -> Result<()> {
        ensure!(
            digest(spec) == self.spec
                && !spec.checks.is_empty()
                && spec
                    .checks
                    .iter()
                    .map(|c| &c.name)
                    .eq(self.checks.iter().map(|c| &c.name))
                && self.failure.is_none(),
            "incomplete baseline results"
        );
        self.phase = None;
        self.passed = self.checks.iter().all(|c| c.passed);
        Ok(())
    }

    fn stopped(&mut self, reason: &str) {
        self.passed = false;
        self.failure = Some(reason.chars().take(1024).collect());
    }
}

impl BaselineSource {
    pub(super) fn verify(&self, state: &Inner, v: &View, report: &Baseline) -> Result<()> {
        ensure!(
            !state.jobs.contains_key(&format!("{}/baseline", v.project)),
            "a new baseline is running"
        );
        let assignment = state
            .settings
            .projects
            .get(&v.project)
            .context("project no longer enrolled")?;
        ensure!(
            assignment.covers(v)
                && report.draft_key(v).as_ref() == Some(&self.expected)
                && report
                    .checks
                    .iter()
                    .any(|c| c.name == self.check && !c.passed),
            "baseline or project changed. Reopen the failed check to draft an objective"
        );
        Ok(())
    }
}

impl Runtime {
    pub(crate) fn baseline_objective(
        &self,
        project: &str,
        action: Action,
        source: &BaselineSource,
    ) -> Result<()> {
        ensure!(
            matches!(
                &action,
                Action::Objective { revision: 1, .. } | Action::Goal { revision: 1, .. }
            ),
            "expected a new objective"
        );
        let state = self.state.lock();
        self.db.append_from_local(
            project,
            &format!("baseline/{project}"),
            action,
            |v, report: Baseline| {
                require_open_exercise(v)?;
                source.verify(&state, v, &report)
            },
        )?;
        drop(state);
        self.bump(project);
        Ok(())
    }

    pub(crate) fn baseline(&self, v: &View) -> Result<Option<Baseline>> {
        let report = self
            .db
            .local::<Baseline>(&format!("baseline/{}", v.project))?;
        let Some(mut r) = report.filter(|r| r.spec == digest(&v.spec) && r.epoch == v.epoch) else {
            return Ok(None);
        };
        if r.phase.is_some() {
            r.passed = false;
            if r.failure.is_none()
                && !self
                    .state
                    .lock()
                    .jobs
                    .contains_key(&format!("{}/baseline", v.project))
            {
                r.stopped("The daemon stopped before the baseline finished. Repeat all checks in a fresh VM.");
            }
        }
        Ok(Some(r))
    }
    pub(crate) fn fail_baseline(&self, job: &Job, reason: &str) -> Result<()> {
        let mut r = self
            .db
            .local::<Baseline>(&format!("baseline/{}", job.project))?
            .filter(|r| {
                r.spec == job.spec
                    && r.epoch == job.epoch
                    && r.started == job.start
                    && r.phase.is_some()
            })
            .unwrap_or_else(|| Baseline::begin(job));
        r.stopped(reason);
        r.checkpoint(self, job)
    }
    pub(crate) fn start_baseline(self: &Arc<Self>, v: &View) -> Result<()> {
        ensure!(
            !v.spec.repos.is_empty() && (1..=128).contains(&v.spec.checks.len()),
            "a baseline requires a pinned project and 1–128 checks"
        );
        ensure!(
            !v.paused && self.db.pending(&v.project)? == 0,
            "project paused or waiting for synchronization"
        );
        let a = self.assigned(v)?;
        ensure!(
            !a.replicated_input || v.spec.git_metadata.is_empty(),
            "Git provenance requires a local checkout"
        );
        if let Some(problem) = self.cargo_problem(v)? {
            bail!("{problem}");
        }
        let job = Job {
            key: format!("{}/baseline", v.project),
            project: v.project.clone(),
            agent: None,
            task: None,
            spec: digest(&v.spec),
            epoch: v.epoch,
            start: now(),
            op: Operation::Baseline,
            provider: None,
            token: self.stop.child_token(),
        };
        self.permitted(&job, v)?;
        let mut state = self.state.lock();
        ensure!(
            state
                .settings
                .projects
                .get(&v.project)
                .is_some_and(|a| a.covers(v))
                && state.settings.contribution.enabled,
            "project or node permissions changed"
        );
        ensure!(
            state
                .installation
                .as_ref()
                .is_none_or(|i| i.kind != "cargo" || i.project != v.project),
            "wait for the dependency installation to finish"
        );
        ensure!(
            state.jobs.is_empty() && !state.testing_hardware(),
            "wait for the current jobs to finish before testing the environment"
        );
        let vm = match &state.settings.vm {
            Some(v) => v.clone(),
            None => self.bundled_vm(&state.settings.guest_defaults)?,
        };
        if let Some(issue) = doctor::guest_issue(&vm) {
            bail!("{issue}");
        }
        vm.require_compatible(&v.spec)?;
        ensure!(
            state.health.free_mib
                >= u64::from(vm.limits.memory_mib)
                    + u64::from(state.settings.contribution.min_free_mib),
            "insufficient guest memory"
        );
        // Replace any prior successful result before dispatch. A crash can
        // leave an incomplete transcript but never a stale green status.
        ensure!(state.fresh_reading(now()), physical::WAITING_FOR_READING);
        self.db.prepay_compute()?;
        Baseline::begin(&job).checkpoint(self, &job)?;
        state.jobs.insert(job.key.clone(), job.clone());
        drop(state);
        self.spawn_job(job);
        self.bump("");
        Ok(())
    }
    pub(crate) async fn run_baseline(&self, job: &Job, v: &View) -> Result<()> {
        let settings = self.settings();
        let vm = match settings.vm {
            Some(vm) => vm,
            None => {
                let vm = self.bundled_vm(&settings.guest_defaults)?;
                std::fs::create_dir_all(&vm.scratch)?;
                vm
            }
        };
        if let Some(issue) = doctor::guest_issue(&vm) {
            bail!("{issue}");
        }
        vm.require_compatible(&v.spec)?;
        self.progress_label(job, "Reading pinned commits", false);
        let tree = self.tree(v).await?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        self.preflight_cargo(v, &tree)?;
        self.progress_label(job, "Starting private VM", false);
        let mut session = Session::for_tree(&vm, job.token.clone(), &tree).await?;
        self.track_guest(job, &session);
        self.progress_label(job, "Loading pinned inputs", false);
        let limit = u64::from(vm.limits.transfer_mib) * 1048576;
        let mut report = Baseline::begin(job);
        report.phase = Some("loading pinned inputs".into());
        report.checkpoint(self, job)?;
        let loaded = self.materialize(&mut session, v, &tree).await;
        report.measure(&session, limit, &tree, loaded.is_ok());
        if let Err(err) = loaded {
            report.checkpoint(self, job)?;
            return Err(err);
        }
        let count = v.spec.checks.len();
        for (index, check) in v.spec.checks.iter().enumerate() {
            report.phase = Some(format!("check {} of {count} · {}", index + 1, check.name));
            report.checkpoint(self, job)?;
            self.permitted(job, &self.db.view(&job.project)?)?;
            self.progress_label(
                job,
                format!("Running check {} of {count}", index + 1),
                false,
            );
            let before = session.remaining_transfer();
            let result = session.check_report(&v.spec, &job.spec, index).await;
            report.measure(&session, limit, &tree, true);
            match result {
                Ok(r) => report.append(
                    &v.spec,
                    r,
                    before.saturating_sub(session.remaining_transfer()),
                ),
                Err(err) => {
                    report.checkpoint(self, job)?;
                    return Err(err);
                }
            }
        }
        report.phase = Some("closing the private VM".into());
        report.checkpoint(self, job)?;
        self.progress_label(job, "Processing check results", false);
        session.finish().await?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        report.finish(&v.spec)?;
        report.checkpoint(self, job)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Result<(tempfile::TempDir, Arc<Runtime>, View, Job)> {
        let tmp = tempfile::tempdir()?;
        let store = Store::open(
            tmp.path().join("data"),
            kithrail_identity::Identity::generate(),
        )?;
        let rt = Runtime::new(store.clone(), tmp.path().into(), None)?;
        let mut policy = ProjectSpec::observe("Baseline test", "Check two commands");
        policy.repos.push(Repository {
            name: "fixture".into(),
            branch: "main".into(),
            remote: "test/fixture".into(),
            revision: "a".repeat(40),
            inputs: vec!["value".into()],
            writable: vec![],
            generated: vec![],
            excluded: vec![],
        });
        for name in ["first", "second"] {
            policy.checks.push(Check {
                name: name.into(),
                repo: "fixture".into(),
                argv: vec!["true".into()],
                visual: false,
                capture_after_stdout: None,
                expected_stdout: None,
            });
        }
        let project = store.create(policy)?;
        let v = store.view(&project)?;
        let job = Job {
            key: format!("{project}/baseline"),
            project: project.clone(),
            agent: None,
            task: None,
            spec: digest(&v.spec),
            epoch: v.epoch,
            start: now(),
            op: Operation::Baseline,
            provider: None,
            token: CancellationToken::new(),
        };
        rt.state
            .lock()
            .settings
            .projects
            .insert(project, Assignment::new(v.spec.clone()));
        Ok((tmp, rt, v, job))
    }

    #[tokio::test]
    async fn follow_up_is_guarded_and_shares_only_the_edited_objective() -> Result<()> {
        let (_tmp, rt, v, job) = fixture()?;
        let p = &v.project;
        let mut b = Baseline::begin(&job);
        for (i, check) in v.spec.checks.iter().enumerate() {
            b.checks.push(CheckSummary {
                name: check.name.clone(),
                status: i as i32,
                passed: i == 0,
                millis: 10,
                output: "/private/example/secret.log".to_owned(),
                problem: (i != 0).then(|| "private-error".into()),
                transfer_bytes: None,
            });
        }
        assert!(b.draft_key(&v).is_none());
        b.finish(&v.spec)?;
        b.checkpoint(&rt, &job)?;
        let expected = b.draft_key(&v).unwrap();
        let draft = |name: &str, expected: &str| -> Control {
            serde_json::from_value(json!({
                "op":"objective","project":p,"title":"Reproduce this on the pinned revision",
                "from_baseline":{"check": name, "expected":expected}
            }))
            .unwrap()
        };
        let request = |name: &str| draft(name, &expected);
        for check in ["first", "unknown"] {
            assert!(rt.control(request(check)).await.is_err());
        }
        rt.state.lock().jobs.insert(job.key.clone(), job.clone());
        assert!(rt.control(request("second")).await.is_err());
        rt.state.lock().jobs.clear();
        // Isolate each cause of staleness. A live checkpoint updates the
        // completion timestamp and can cross a second even on a quiet host.
        let key = format!("baseline/{p}");
        let held = |approval: Option<&str>| -> Control {
            serde_json::from_value(json!({
                "op":"farm","request":{"action":"create_held","approval":approval,"draft":{
                    "project":p,"title":"Check the second failure","mode":"funded",
                    "goal":{"persistent":true,"expected":digest(&v.spec),"target":null},
                    "from_baseline":{"check":"second","expected":expected}
                }}
            }))
            .unwrap()
        };
        let reserved = rt.control(held(None)).await?;
        let run = b.run.replace(id());
        rt.db.set_local(&key, &b)?;
        assert!(
            rt.control(held(reserved["approval"].as_str()))
                .await
                .is_err()
        );
        assert_eq!(rt.farm_request(FarmRequest::Status)?["holds"], json!([]));
        assert!(rt.db.view(p)?.objectives.is_empty());
        assert!(rt.control(request("second")).await.is_err());
        b.run = run;
        b.checks[1].output.push('!');
        rt.db.set_local(&key, &b)?;
        assert!(rt.control(request("second")).await.is_err());
        b.checks[1].output.pop();
        assert_eq!(b.draft_key(&v).as_ref(), Some(&expected));
        b.finished += 1;
        rt.db.set_local(&key, &b)?;
        assert!(rt.control(request("second")).await.is_err());
        assert!(rt.db.view(p)?.objectives.is_empty());

        let current = rt.baseline(&v)?.unwrap().draft_key(&v).unwrap();
        assert_ne!(current, expected);
        let reply = rt.control(draft("second", &current)).await?;
        let saved = rt.db.view(p)?;
        assert_eq!(
            saved.objectives[reply["objective"].as_str().unwrap()].title,
            "Reproduce this on the pinned revision"
        );
        assert!(saved.candidates.is_empty());
        let history = serde_json::to_string(&rt.db.records(p, &rt.db.record_ids(p)?)?)?;
        for local in ["secret.log", "private-error", &expected, &current] {
            assert!(!history.contains(local));
        }
        assert!(rt.baseline(&saved)?.unwrap().draft_key(&saved).is_some());
        // A stale invitation can never authorize a later run. Preview the
        // original pinned failure again before creating the held goal.
        b.finished -= 1;
        rt.db.set_local(&key, &b)?;
        let reserved = rt.control(held(None)).await?;
        let created = rt.control(held(reserved["approval"].as_str())).await?;
        let objective = created["objective"].as_str().unwrap();
        assert!(rt.db.view(p)?.goals[objective].persistent);
        assert_eq!(
            rt.farm_request(FarmRequest::Status)?["holds"][0]["objective"],
            objective
        );
        let history = serde_json::to_string(&rt.db.records(p, &rt.db.record_ids(p)?)?)?;
        for local in [
            "secret.log",
            "private-error",
            &expected,
            reserved["approval"].as_str().unwrap(),
        ] {
            assert!(!history.contains(local));
        }
        Ok(())
    }

    #[test]
    fn baseline_previews_keep_results_and_diagnostics_without_splitting_utf8() {
        assert_eq!(preview("", ""), "");
        assert_eq!(preview("  6 passed\n", ""), "6 passed");
        assert_eq!(preview(" ", "aborted\n"), "aborted");
        assert_eq!(preview("one\n", "two\n"), "one\ntwo");
        assert_eq!(preview(&"a".repeat(4096), "").len(), 4096);

        let build = "Unpacking a dependency\n".repeat(330) + "Finished the build";
        let outcome = preview("6 passed\n", &build);
        assert!(outcome.starts_with("6 passed\n[stderr]\n[earlier output omitted]"));
        assert!(outcome.ends_with("Finished the build") && outcome.len() <= 4096);
        let verbose = "🚂".repeat(4096) + "Footer with totals";
        for text in [
            preview(&verbose, ""),
            preview("", &verbose),
            preview(&verbose, "Exit code 1"),
            preview("Exit code 1", &verbose),
            preview(&verbose, &build),
            preview(&build, &verbose),
        ] {
            assert!(text.len() <= 4096 && !text.contains(char::REPLACEMENT_CHARACTER));
            assert!(
                text.contains("Footer with totals") && text.contains("[earlier output omitted]")
            );
        }
        assert!(preview(&verbose, &build).ends_with("Finished the build"));
        assert!(preview(&build, &verbose).contains("Finished the build"));
        assert!(preview(&verbose, "Exit code 1").ends_with("Exit code 1"));
        assert!(preview("Exit code 1", &verbose).starts_with("Exit code 1"));
    }

    #[test]
    fn partial_transcripts_fail_closed_across_restarts_and_retries() -> Result<()> {
        let (_tmp, rt, v, job) = fixture()?;
        let store = &rt.db;
        let project = &v.project;
        let result = |index: usize| {
            let c = &v.spec.checks[index];
            Report {
                version: 1,
                spec: job.spec.clone(),
                artifact: job.spec.clone(),
                check: c.name.clone(),
                recipe: digest(c),
                status: 0,
                stdout: "passed".into(),
                stderr: String::new(),
                truncated: false,
                millis: 10,
                screenshot: None,
                reviewer: None,
            }
        };
        let mut partial = Baseline::begin(&job);
        partial.append(&v.spec, result(0), 128);
        partial.phase = Some("check 2 of 2 · second".into());
        partial.transfer = Some(Transfer {
            used: 183,
            limit: 1024,
        });
        assert!(partial.finish(&v.spec).is_err());
        partial.checkpoint(&rt, &job)?;
        rt.state.lock().jobs.insert(job.key.clone(), job.clone());
        assert!(rt.baseline(&v)?.unwrap().failure.is_none());
        rt.state.lock().jobs.clear();
        let stopped = rt.baseline(&v)?.unwrap();
        assert!(!stopped.passed && stopped.failure.is_some());
        assert_eq!(stopped.checks.len(), 1);
        assert_eq!(stopped.checks[0].transfer_bytes, Some(128));
        assert_eq!(stopped.transfer.unwrap().used, 183);
        rt.fail_baseline(&job, "transfer limit reached")?;
        let mut interrupted = rt.baseline(&v)?.unwrap();
        assert_eq!(
            interrupted.failure.as_deref(),
            Some("transfer limit reached")
        );
        assert_eq!(interrupted.checks[0].output, "passed");
        interrupted.append(&v.spec, result(1), 0);
        assert!(interrupted.finish(&v.spec).is_err());

        let mut repeat = Baseline::begin(&job);
        repeat.checkpoint(&rt, &job)?;
        assert!(rt.baseline(&v)?.unwrap().checks.is_empty());
        repeat.append(&v.spec, result(0), 0);
        repeat.append(&v.spec, result(1), 0);
        repeat.checks.swap(0, 1);
        assert!(repeat.finish(&v.spec).is_err());
        repeat.checks.swap(0, 1);
        repeat.finish(&v.spec)?;
        repeat.checkpoint(&rt, &job)?;
        let done = rt.baseline(&v)?.unwrap();
        assert!(done.passed && done.phase.is_none() && done.failure.is_none());
        assert!(done.draft_key(&v).is_none());

        // Previously completed reports have no transfer meter or phase.
        let mut previous = serde_json::to_value(done)?;
        for key in ["phase", "transfer"] {
            previous.as_object_mut().unwrap().remove(key);
        }
        for check in previous["checks"].as_array_mut().unwrap() {
            check.as_object_mut().unwrap().remove("transfer_bytes");
        }
        store.set_local(&format!("baseline/{project}"), &previous)?;
        let compatible = rt.baseline(&v)?.unwrap();
        assert!(compatible.passed && compatible.transfer.is_none());
        assert!(compatible.checks[0].transfer_bytes.is_none());
        Ok(())
    }
}
