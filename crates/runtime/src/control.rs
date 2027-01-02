//! Local control plane. Only these specific intents may be submitted to the
//! daemon. A client cannot inject a signed vote, completion or VM command.
use super::*;
use kithrail_inference::Contribution;
use kithrail_store::{Allowance, Exposure};
use kithrail_sync::Address;
#[cfg(unix)]
use std::{
    fs,
    os::unix::fs::{FileTypeExt, PermissionsExt},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(windows)]
use tokio::net::windows::named_pipe::NamedPipeServer as ControlStream;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream as ControlStream};

// Only the built-in exercise has a single, two-commit output. A normal
// project, even one with a matching name, can accept more objectives.
pub(super) fn finished_exercise(view: &View) -> Result<bool> {
    Ok(!view.publication_order.is_empty() && kithrail_project::example_basis(view)?.is_some())
}

pub(super) fn require_open_exercise(view: &View) -> Result<()> {
    ensure!(
        !finished_exercise(view)?,
        "The exercise is finished. Create another example or use a project for more work."
    );
    Ok(())
}

// Evidence can be opened from a decision after the project has moved on.
// Do not infer success from exit status or trust fields supplied by a guest.
pub(super) fn inspect_receipt(view: &View, object: &str, bytes: &[u8]) -> Result<Value> {
    let report: kithrail_isolation::Report = serde_json::from_slice(bytes)?;
    let (candidate, finding) = view
        .candidates
        .values()
        .find_map(|c| {
            c.findings()
                .find(|(f, reviewer)| {
                    f.proof == object
                        && f.check == report.check
                        && *reviewer == report.reviewer.as_ref()
                })
                .map(|(f, _)| (c, f))
        })
        .context("This evidence has no matching validation record")?;
    let Ok((spec, path)) = view.publication_path(&candidate.spec) else {
        return Ok(
            json!({"problem":"The original check settings are unavailable. This report is historical."}),
        );
    };
    let problem = report
        .verify(&spec, &candidate.artifact)
        .and_then(|_| {
            if let Some(target) = candidate
                .measurement
                .as_ref()
                .filter(|t| t.check == report.check)
            {
                target.check_recipe(&spec)?;
                target.assess(&report.stdout)?;
            }
            ensure!(finding.passed, "The validator recorded a failed check");
            Ok(())
        })
        .err()
        .map(|e| e.to_string());
    let check = spec.checks.iter().find(|c| c.name == finding.check);
    Ok(json!({
        "problem": problem,
        "goal": candidate.measurement.as_ref()
            .filter(|t| t.check == report.check).map(Target::description),
        "expected_stdout": check.and_then(|c| c.expected_stdout.as_ref()),
        "capture_after_stdout": check.and_then(|c| c.capture_after_stdout.as_ref()),
        "monitored": !spec.protected_paths.is_empty(),
        "historical": !path.is_empty()
    }))
}

/// Local optimistic concurrency guard. Only the user-edited objective is shared.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaselineSource {
    pub expected: Id,
    pub check: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "op", rename_all = "snake_case")]
pub enum Control {
    Supervise {
        request: SupervisionRequest,
    },
    PhysicalLimits {
        expected: Option<Id>,
        limits: Option<kithrail_store::PhysicalLimits>,
    },
    Farm {
        request: FarmRequest,
    },
    PublicWork {
        request: PublicWorkRequest,
    },
    Agent {
        project: Id,
        agent: Id,
        action: LifecycleAction,
        expected: Option<Id>,
    },
    Machine,
    ConfirmMachine {
        expected: Id,
    },
    TrackVolume {
        expected: Id,
        enabled: bool,
    },
    Rewards {
        request: RewardRequest,
    },
    Fleet {
        request: FleetRequest,
    },
    Outcome {
        project: Id,
        objective: Option<Id>,
        after: Option<Id>,
    },
    NetworkActivity,
    Recap {
        project: Option<Id>,
        #[serde(default)]
        include_read: bool,
        after: Option<Id>,
        mark_seen: Option<Id>,
    },
    ChallengeFinding {
        project: Id,
        record: Id,
        reason: String,
    },
    ResolveFinding {
        project: Id,
        record: Id,
        challenge: Id,
        uphold: bool,
        reason: String,
    },
    Contributions {
        project: Id,
        after: Option<Id>,
    },
    Contribution {
        project: Id,
        candidate: Id,
    },
    AttestOutcome {
        project: Id,
        objective: Id,
        challenge: Option<Id>,
        public_listing: Option<Box<kithrail_identity::Signed<PublicTaskListing>>>,
    },
    AttestFinding {
        project: Id,
        candidate: Id,
        contribution: Id,
        challenge: Id,
    },
    AuthorizeRoster {
        project: Id,
        objective: Id,
        request: Box<FarmRoster>,
        approve: Option<Id>,
    },
    Benchmark {
        request: Box<BenchmarkAction>,
    },
    InspectBenchmark {
        project: Id,
        repository: String,
        skill: String,
        variant: u8,
    },
    Status {
        project: Option<Id>,
        focus: Option<Id>,
    },
    CheckRelease {},
    MaintenanceStatus {
        project: Id,
    },
    RenewalWindow {
        project: Id,
        terms: RenewalTerms,
        approval: Option<Id>,
    },
    StopRenewals {
        project: Id,
        revision: Id,
    },
    InspectIntake {
        project: Id,
        request: IntakeRequest,
    },
    EnableIntake {
        project: Id,
        request: IntakeRequest,
        approval: Id,
    },
    DisableIntake {
        project: Id,
        revision: Id,
    },
    CheckIntake {
        project: Id,
    },
    IntakeStatus {
        project: Id,
    },
    DismissIntake {
        project: Id,
        objective: Id,
        revision: u32,
    },
    Doctor {
        #[serde(default)]
        verify: bool,
    },
    Relocate {
        expected: Option<Id>,
        /// Update only the connected local models on this reviewed project.
        #[serde(default)]
        match_local: Option<Id>,
        #[serde(default)]
        approved_spec: Option<Id>,
    },
    CheckGuest {},
    CheckGraphics {
        #[serde(default)]
        blender: bool,
        #[serde(default)]
        preview: bool,
    },
    Revision,
    Identity,
    Portrait {
        avatar: Avatar,
    },
    InspectRepository {
        root: PathBuf,
    },
    InspectRevisions {
        project: Id,
        spec: Id,
        #[serde(default)]
        offset: usize,
    },
    UpdateRevisions {
        project: Id,
        spec: Id,
        expected: Id,
    },
    ImportRepository {
        root: PathBuf,
        spec: ProjectSpec,
        expected: Option<Id>,
    },
    PreviewRepository {
        root: PathBuf,
        spec: ProjectSpec,
        filter: kithrail_project::AccessFilter,
        expected: Option<Id>,
    },
    LocalTemplate {
        preset: kithrail_project::Preset,
    },
    PreviewCheckouts {
        input: kithrail_project::CheckoutRequest,
    },
    ConnectCheckouts {
        input: kithrail_project::CheckoutRequest,
        expected: Id,
    },
    GameTemplate,
    KithrailTemplate {
        proposal: bool,
    },
    CreateExample,
    CreateTeamExample {
        providers: std::collections::BTreeSet<String>,
    },
    Create {
        spec: ProjectSpec,
    },
    UpdateProject {
        project: Id,
        spec: ProjectSpec,
        expected: Id,
    },
    Objective {
        project: Id,
        title: String,
        #[serde(default)]
        priority: Priority,
        from_baseline: Option<BaselineSource>,
        goal: Option<GoalInput>,
    },
    Steer {
        project: Id,
        objective: Id,
        revision: u32,
        title: String,
        goal: Option<GoalInput>,
    },
    Plan {
        project: Id,
        objective: Id,
        revision: u32,
        tasks: Vec<Work>,
    },
    Mention {
        project: Id,
        task: Id,
        round: u32,
        target: Id,
        text: String,
    },
    Respond {
        project: Id,
        request: Id,
        text: String,
    },
    Audience,
    Announce {
        expected: Id,
        text: String,
    },
    Message {
        project: Id,
        channel: Channel,
        text: String,
    },
    Note {
        project: Id,
        note: Note,
    },
    Answer {
        project: Id,
        task: Id,
        round: u32,
        question: String,
        text: String,
    },
    Reopen {
        project: Id,
        task: Id,
        round: u32,
        accepted: Option<Id>,
        reason: String,
    },
    Cancel {
        project: Id,
        task: Id,
        round: u32,
    },
    Permit {
        project: Id,
        candidate: Id,
    },
    VisualAssessment {
        project: Id,
        candidate: Id,
        proofs: std::collections::BTreeSet<Id>,
        approve: bool,
        evidence: String,
    },
    Pause {
        project: Option<Id>,
        paused: bool,
    },
    StopLocal,
    PreviewCompute {
        request: ComputeRequest,
    },
    OfferCompute {
        request: ComputeRequest,
        approval: Id,
    },
    EndOffer,
    OfferStatus,
    VerifyHoldings {
        project: Id,
    },
    RetryReview {
        project: Id,
        candidate: Id,
        agent: Id,
        expected: Id,
    },
    ReviewGroups {
        project: Id,
        proposal: Option<ReviewGroups>,
        confirm: Option<Id>,
    },
    Contribute {
        settings: Contribution,
        limits: Option<ResourceLimits>,
        expected: Option<Id>,
    },
    Thread {
        project: Id,
        channel: Channel,
        before: Option<Id>,
    },
    Decisions {
        project: Id,
        before: Option<Id>,
    },
    Decision {
        project: Id,
        id: Id,
    },
    Symbols {
        project: Id,
        spec: Option<Id>,
        query: String,
    },
    Search {
        project: Id,
        query: String,
        #[serde(default)]
        decisions_only: bool,
    },
    Evidence {
        project: Id,
        object: Id,
        /// Wrap the original JSON with an independent local check result.
        #[serde(default)]
        inspect: bool,
    },
    Patch {
        project: Id,
        candidate: Id,
        repo: Id,
    },
    SavePatch {
        project: Id,
        candidate: Id,
        repo: Id,
        output: PathBuf,
    },
    SaveDocument {
        project: Id,
        candidate: Id,
        output: PathBuf,
    },
    FinishExample {
        project: Id,
        candidate: Id,
        output: PathBuf,
    },
    Adoption {
        project: Id,
        candidate: Id,
        expected: Option<Vec<ExternalCommit>>,
    },
    Export {
        project: Id,
        object: Id,
        output: PathBuf,
    },
    Invite {
        project: Id,
        grant: Grant,
        ttl: u64,
    },
    Join {
        owner: Id,
        invite: String,
        ticket: Option<String>,
    },
    Revoke {
        project: Id,
        device: Id,
    },
    Ticket {
        project: Id,
    },
    Pair {
        ticket: String,
    },
    ImportIntroductions,
    Profile {
        project: Id,
        agent: Id,
        profile: Profile,
    },
    SetupEnvironment {
        project: Id,
        approved_spec: Id,
        #[serde(default)]
        expected_limits: Option<Id>,
        validation: bool,
        #[serde(default)]
        while_active: Option<bool>,
        #[serde(default)]
        roots: kithrail_project::Roots,
        #[serde(default)]
        replicated: bool,
    },
    SetupLocal {
        project: Id,
        approved_spec: Id,
        #[serde(default)]
        expected_limits: Option<Id>,
        validation: bool,
        #[serde(default)]
        roots: kithrail_project::Roots,
        #[serde(default)]
        replicated: bool,
        #[serde(default)]
        drafts: bool,
        #[serde(default)]
        while_active: bool,
        #[serde(default)]
        options: LocalSetup,
    },
    SetupTeam {
        project: Id,
        approved_spec: Id,
        #[serde(default)]
        expected_limits: Option<Id>,
        validation: bool,
        #[serde(default)]
        roots: kithrail_project::Roots,
        #[serde(default)]
        replicated: bool,
        #[serde(default)]
        while_active: bool,
        team: Vec<LocalSetup>,
    },
    ProjectFocus {
        preview: Option<kithrail_scheduler::focus::Policy>,
    },
    SetProjectFocus {
        expected: Id,
        policy: kithrail_scheduler::focus::Policy,
    },
    ModelLicenses {
        project: Option<Id>,
    },
    SetModelLicenses {
        project: Option<Id>,
        expected: Id,
        allowed: kithrail_core::ModelLicenses,
    },
    SetModelTrials {
        project: Id,
        expected: Id,
        policy: Option<TrialPolicy>,
    },
    ModelTrials {
        project: Id,
    },
    RetestLocal {
        project: Id,
        expected: Id,
        test: LocalRetest,
    },
    ChangeTrial {
        project: Id,
        change: TrialAction,
    },
    TrialTerms {
        model: String,
    },
    OllamaTerms {
        library: Option<PathBuf>,
        reference: String,
        expected: Id,
    },
    InspectOllama {
        library: Option<PathBuf>,
    },
    ImportOllama {
        library: Option<PathBuf>,
        reference: String,
        expected: Id,
        accept_license: bool,
        quota_mib: Option<u32>,
    },
    TestOllama {
        model: Id,
    },
    InspectCargo {
        project: Id,
        #[serde(default)]
        locks: Vec<Id>,
    },
    PrepareCargo {
        project: Id,
        locks: Vec<Id>,
        id: Id,
        quota_mib: u32,
    },
    RemoveCargo {
        project: Id,
        id: Id,
    },
    CancelInstall {
        id: Id,
    },
    CodexLogin,
    CursorAuth {
        request: CursorAccess,
    },
    CodexLogout,
    CancelLogin,
    ProviderModels {
        source: Source,
    },
    SetupProvider {
        project: Id,
        options: ProviderSetup,
    },
    Withdraw {
        account: Id,
    },
    Account {
        account: Id,
    },
    BillingHistory {
        account: Id,
        before: Option<u64>,
    },
    AuthorizeProvider {
        source: Source,
        payment: kithrail_providers::Payment,
        allowance: Allowance,
        #[serde(default)]
        unused_only: bool,
    },
    Settings,
    Configure {
        settings: Box<Settings>,
    },
    Detach {
        project: Id,
        binding: Option<Id>,
    },
    Baseline {
        project: Id,
    },
    BenchmarkModel {
        project: Id,
        binding: Id,
        #[serde(default)]
        review: bool,
    },
    BenchmarkEdits {
        project: Id,
        binding: Id,
    },
    Assign {
        project: Id,
        #[serde(default)]
        roots: kithrail_project::Roots,
        #[serde(default)]
        replicated: bool,
    },
    PreviewShare {
        project: Id,
        expected: Option<Id>,
        #[serde(default)]
        query: String,
        #[serde(default)]
        offset: usize,
    },
    Share {
        project: Id,
        expected: Option<Id>,
    },
    Refresh {
        project: Id,
    },
    Allowance {
        account: Id,
        allowance: Allowance,
    },
    Settle {
        account: Id,
        reservation: Id,
        actual: Exposure,
    },
    Publisher {
        project: Id,
    },
    PublicationMode {
        project: Id,
        state: Id,
        enabled: bool,
    },
    DiscoverPublisher {
        project: Id,
        state: Id,
        app: kithrail_publisher::Discovery,
    },
    InspectPublisher {
        enrollment: kithrail_publisher::Enrollment,
        approval: Option<Id>,
    },
    WithdrawPublisher {
        project: Id,
    },
    Authority {
        project: Id,
        state: Id,
        publisher: Id,
        enabled: bool,
        #[serde(default)]
        previous_access_removed: bool,
    },
    Backup {
        path: PathBuf,
    },
    Shutdown,
}

impl Runtime {
    fn create_scoped(
        &self,
        a: Assignment,
        objects: &[Vec<u8>],
        records: Vec<Action>,
    ) -> Result<Id> {
        let mut state = self.state.lock();
        ensure!(
            state.settings.projects.len() < 256,
            "too many enrolled projects"
        );
        let p = id();
        let mut settings = state.settings.clone();
        let spec = a.spec.clone();
        settings.projects.insert(p.clone(), a);
        self.db.initialize(
            &p,
            spec,
            Some(&serde_json::to_vec(&settings)?),
            objects,
            records,
        )?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        state.settings = settings;
        drop(state);
        self.bump(&p);
        Ok(p)
    }
    async fn guided_repository(
        &self,
        root: PathBuf,
        spec: &ProjectSpec,
        expected: Option<Id>,
    ) -> Result<(kithrail_project::Roots, kithrail_project::Tree)> {
        spec.check()?;
        let [repo] = spec.repos.as_slice() else {
            bail!("choose one repository or import a multi-repository specification")
        };
        ensure!(
            !spec.publish
                && spec.allowed_providers.contains("local")
                && spec
                    .allowed_providers
                    .iter()
                    .all(|s| matches!(s.as_str(), "local" | "codex" | "claude" | "cursor")),
            "guided imports require proposal mode"
        );
        ensure!(
            !repo.inputs.is_empty() && !spec.checks.is_empty(),
            "choose input paths and a mandatory check"
        );
        ensure!(
            repo.inputs
                .iter()
                .all(|path| kithrail_project::allowed(repo, path))
                && repo
                    .writable
                    .iter()
                    .all(|path| kithrail_project::editable(spec, repo, path)),
            "check input paths and keep writable files within the selected inputs"
        );
        let info = kithrail_project::inspect(&root).await?;
        ensure!(
            repo.name == info.name
                && repo.revision == info.revision
                && repo.branch == info.branch
                && repo.remote == info.remote,
            "the checkout has changed. Inspect it again before continuing"
        );
        let roots = [(repo.name.clone(), root)].into();
        let limits = self.settings().max_cache_mib;
        let tree = kithrail_project::Tree::open(spec, &roots, u64::from(limits) * 1048576).await?;
        tree.check_import_paths().await?;
        ensure!(
            expected.is_none_or(|key| key == tree.fingerprint()),
            "the selected files or access rules changed. Preview file access again"
        );
        Ok((roots, tree))
    }

    pub(crate) fn access(&self, project: &str) -> Result<View> {
        self.db
            .charter(project)?
            .current()
            .grant(&self.db.identity().id(), now())?;
        self.db.view(project)
    }

    /// Local editing guard only. Signed history still replays under its original
    /// rules, and appending a change rechecks the author and previous spec.
    pub(super) fn editable_spec(&self, project: &str, expected: &str) -> Result<ProjectSpec> {
        let charter = self.db.charter(project)?;
        let policy = charter.current();
        let node = self.db.identity().id();
        policy.execution_grant(&node, now())?;
        ensure!(
            node == policy.owner || node == policy.publisher,
            "project settings require owner or publisher"
        );
        let view = self.db.view(project)?;
        ensure!(
            digest(&view.spec) == expected,
            "The project changed. Reopen the specification to review the latest version"
        );
        ensure!(
            kithrail_project::example_basis(&view)?.is_none(),
            "The built-in exercise requires its original snapshot. Create another example to choose different providers."
        );
        Ok(view.spec)
    }

    fn interrupt_task(&self, p: &str, task: &str, reason: &str) -> Result<()> {
        let v = self.access(p)?;
        let node = self.db.identity().id();
        for job in self
            .state
            .lock()
            .jobs
            .values()
            .filter(|j| j.project == p && j.task.as_deref() == Some(task))
        {
            job.token.cancel()
        }
        for a in v.attempts.values().filter(|a| {
            a.task == task
                && a.failure.is_none()
                && !a.suspended
                && a.result.is_none()
                && v.agents[&a.agent].node == node
        }) {
            let _ = self.event(
                p,
                Action::Checkpoint {
                    continued_from: None,
                    attempt: a.id.clone(),
                    artifact: a.artifact.clone(),
                    summary: format!("{reason} {}", a.checkpoint.as_deref().unwrap_or(""))
                        .chars()
                        .take(1500)
                        .collect(),
                    suspend: true,
                },
            );
        }
        Ok(())
    }
    fn create_example(
        &self,
        selected: Option<&std::collections::BTreeSet<String>>,
    ) -> Result<Value> {
        let (spec, snapshot, objects) = match selected {
            Some(providers) => kithrail_project::team_example(providers)?,
            None => kithrail_project::example()?,
        };
        let mut a = Assignment::new(spec);
        a.replicated_input = true;
        let objective = id();
        let mut actions = vec![
            Action::Snapshot { snapshot },
            Action::Goal {
                id: objective.clone(),
                title: kithrail_project::SAMPLE_TITLE.trim().to_owned(),
                priority: Priority::Directed,
                revision: 1,
                goal: Goal {
                    persistent: true,
                    target: None,
                },
            },
        ];
        // Start atomically paused so other projects can keep working while
        // the owner enrolls individual accounts, reviewers and a validator.
        if selected.is_some() {
            actions.push(Action::Pause { paused: true });
        }
        let p = self.create_scoped(a, &objects, actions)?;
        Ok(json!({"project":p,"objective":objective}))
    }

    /// This command can only produce an offline bundle of the two built-in
    /// files. An existing checkout and general project commits are out of scope.
    fn finish_example(
        &self,
        project: &str,
        candidate: &str,
        output: &std::path::Path,
    ) -> Result<Value> {
        ensure!(
            output.is_absolute()
                && output.extension().is_some_and(|ext| ext == "bundle")
                && !output.try_exists()?,
            "choose a new absolute .bundle filename"
        );
        let mut view = self.access(project)?;
        let charter = self.db.charter(project)?;
        let policy = charter.current();
        let node = self.db.identity().id();
        ensure!(
            policy.publisher == node
                && policy.grant(&node, now())?.trusted
                && self.assigned(&view)?.replicated_input
                && self.db.pending(project)? == 0
                && policy.epoch == view.epoch,
            "the enrolled exercise publisher must be current"
        );
        let base = kithrail_project::example_basis(&view)?.context("not the built-in exercise")?;
        let c = view.candidates.get(candidate).context("unknown proposal")?;
        let task = &view.tasks[&c.task];
        let complete = !c.adopted.is_empty();
        if complete {
            ensure!(
                task.accepted.as_deref() == Some(candidate)
                    && view.state(task, now()) == State::Completed
                    && view.publication_order == [candidate]
                    && !c.reopened
                    && c.invalidated_by.is_none(),
                "the example was reopened or replaced"
            );
        } else {
            ensure!(
                !view.paused
                    && view.publication_order.is_empty()
                    && c.staged.is_empty()
                    && view.winner(&c.task).is_some_and(|w| w.id == candidate),
                "the exercise needs a current winning approval"
            );
        }
        // Validate the immutable receipts against the original inputs even
        // when reproducing a previous export after the project has advanced.
        view.spec = base;
        self.verify(&view, c)?;
        let set = self.load_change(&view, c)?;
        let (receipt, bundle) = kithrail_project::example_bundle_for(&view.spec, &set)?;
        if complete {
            ensure!(
                c.adopted.as_slice() == std::slice::from_ref(&receipt),
                "the saved revision differs from the exercise"
            )
        }
        let bytes = kithrail_store::save_private(output, bundle.as_slice())?;
        if !complete {
            self.record_integration(
                &view,
                c,
                set.summary,
                Action::Adopt {
                    candidate: candidate.into(),
                    commits: vec![receipt.clone()],
                },
            )
            .context(
                "the bundle was saved but the project changed before its result could be recorded",
            )?;
            self.interrupt_obsolete(project);
        }
        Ok(
            json!({"candidate":candidate,"commit":receipt.commit,"path":output,"bytes":bytes,"completed":true}),
        )
    }
    pub async fn control(self: &Arc<Self>, intent: Control) -> Result<Value> {
        use Control::*;
        if self.machine.lock().review_required() {
            ensure!(
                matches!(
                    &intent,
                    Machine
                        | ConfirmMachine { .. }
                        | Status { .. }
                        | Identity
                        | Revision
                        | Backup { .. }
                        | StopLocal
                        | Supervise {
                            request: SupervisionRequest::List {}
                                | SupervisionRequest::Revoke { .. }
                        }
                        | Shutdown
                        | Fleet {
                            request: FleetRequest::Disable {}
                        }
                        | Rewards {
                            request: RewardRequest::Status
                                | RewardRequest::Disable
                                | RewardRequest::Revoke
                                | RewardRequest::ForgetStatement
                        }
                ),
                "review the replacement computer before assigning work"
            );
        }
        match intent {
            Supervise { request } => return self.supervise(request).await,
            PhysicalLimits { expected, limits } => {
                return self.physical_limits(expected.as_deref(), limits);
            }
            Farm { request } => return self.farm_request(request),
            PublicWork { request } => return self.public_work(request),
            Agent {
                project,
                agent,
                action,
                expected,
            } => return self.agent_control(&project, &agent, action, expected.as_deref()),
            Machine => return Ok(self.machine_status()),
            ConfirmMachine { expected } => return self.update_machine(&expected, None),
            TrackVolume { expected, enabled } => {
                return self.update_machine(&expected, Some(enabled));
            }
            Rewards { request } => return self.rewards(request),
            Fleet { request } => return self.fleet(request),
            NetworkActivity => return self.network_activity().await,
            Recap {
                project,
                include_read,
                after,
                mark_seen,
            } => {
                let rt = self.clone();
                return tokio::task::spawn_blocking(move || {
                    rt.recap(
                        project.as_deref(),
                        include_read,
                        after.as_deref(),
                        mark_seen.as_deref(),
                    )
                })
                .await?;
            }
            Outcome {
                project,
                objective,
                after,
            } => {
                let rt = self.clone();
                return tokio::task::spawn_blocking(move || {
                    rt.outcome(&project, objective.as_deref(), after.as_deref())
                })
                .await?;
            }
            ChallengeFinding {
                project,
                record,
                reason,
            } => {
                let event = self.event(&project, Action::ChallengeFinding { record, reason })?;
                return Ok(json!({"challenge":event}));
            }
            ResolveFinding {
                project,
                record,
                challenge,
                uphold,
                reason,
            } => {
                let event = self.event(
                    &project,
                    Action::ResolveFinding {
                        record,
                        challenge,
                        uphold,
                        reason,
                    },
                )?;
                return Ok(json!({"resolution":event}));
            }
            Contributions { project, after } => {
                let view = self.access(&project)?;
                let issuer = self.db.identity().id();
                let local = self
                    .db
                    .object_ids(&project)?
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>();
                let mut candidates = Vec::new();
                let mut next: Option<Id> = None;
                let mut last = None;
                for (id, candidate) in &view.candidates {
                    if after.as_ref().is_some_and(|cursor| id <= cursor) {
                        continue;
                    }
                    if candidates.len() == 50 {
                        next = last;
                        break;
                    }
                    let statement = view.contribution(&issuer, id)?;
                    let proofs = candidate
                        .findings()
                        .map(|(f, _)| &f.proof)
                        .chain(
                            view.reproductions
                                .get(id)
                                .into_iter()
                                .flat_map(|r| r.findings.iter().map(|f| &f.observation.proof)),
                        )
                        .chain(std::iter::once(&candidate.artifact))
                        .collect::<std::collections::BTreeSet<_>>();
                    let missing = proofs.iter().filter(|id| !local.contains(**id)).count();
                    let contributions: Vec<_> =
                        statement.parts.iter().map(|part| part.kind).collect();
                    candidates.push(json!({
                        "candidate": id,
                        "task": candidate.task,
                        "gate": statement.gate,
                        "current": statement.current,
                        "repository_receipts": statement.repository_receipts,
                        "contributions": contributions,
                        "referenced_objects": proofs.len(),
                        "missing_locally": missing
                    }));
                    last = Some(id.clone());
                }
                return Ok(json!({
                    "issuer": issuer,
                    "scope": view.contribution_scope(),
                    "candidates": candidates,
                    "next": next
                }));
            }
            AttestOutcome {
                project,
                objective,
                challenge,
                public_listing,
            } => {
                return self.attestation_for_listing(
                    &project,
                    &objective,
                    challenge,
                    public_listing.as_deref(),
                );
            }
            AttestFinding {
                project,
                candidate,
                contribution,
                challenge,
            } => {
                return Ok(serde_json::to_value(self.confirm_finding(
                    &project,
                    &candidate,
                    &contribution,
                    &challenge,
                )?)?);
            }
            InspectBenchmark {
                project,
                repository,
                skill,
                variant,
            } => {
                return self
                    .inspect_benchmark(&project, &repository, &skill, variant)
                    .await;
            }
            Benchmark { request } => return self.benchmark(*request),
            AuthorizeRoster {
                project,
                objective,
                request,
                approve,
            } => {
                return self.authorize_roster(&project, &objective, *request, approve.as_deref());
            }
            Contribution { project, candidate } => {
                let view = self.access(&project)?;
                self.verify_witness(
                    &view,
                    view.candidates
                        .get(&candidate)
                        .context("unknown candidate")?,
                )?;
                let identity = self.db.identity();
                let statement = view.contribution(&identity.id(), &candidate)?;
                let signed = identity.sign(CONTRIBUTION_DOMAIN, statement);
                ensure!(
                    serde_json::to_vec(&signed)?.len() <= CONTRIBUTION_LIMIT,
                    "receipt too large"
                );
                return Ok(serde_json::to_value(signed)?);
            }
            Status { project, focus } => {
                return self.dashboard_focused(project.as_deref(), focus.as_deref());
            }
            CheckRelease {} => return check_release().await,
            MaintenanceStatus { project } => {
                return self.maintenance_status(&self.access(&project)?);
            }
            RenewalWindow {
                project,
                terms,
                approval,
            } => return self.configure_renewals(&project, terms, approval.as_deref()),
            StopRenewals { project, revision } => return self.stop_renewals(&project, &revision),
            InspectIntake { project, request } => {
                return self.configure_intake(&project, request, None).await;
            }
            EnableIntake {
                project,
                request,
                approval,
            } => {
                return self
                    .configure_intake(&project, request, Some(approval))
                    .await;
            }
            DisableIntake { project, revision } => return self.disable_intake(&project, revision),
            CheckIntake { project } => return self.check_intake(&project).await,
            IntakeStatus { project } => return self.intake_status(&self.access(&project)?),
            DismissIntake {
                project,
                objective,
                revision,
            } => return self.dismiss_intake(&project, objective, revision),
            Doctor { verify } => {
                let s = self.settings();
                let configured = if s.relocation()?.is_some() {
                    None
                } else {
                    s.vm
                };
                return inspect_installation(&self.home, configured, &s.guest_defaults, verify)
                    .await;
            }
            Relocate {
                expected,
                match_local,
                approved_spec,
            } => {
                ensure!(
                    match_local.is_some() == approved_spec.is_some()
                        && (expected.is_some() || match_local.is_none()),
                    "automatic matching requires an installation confirmation and reviewed project"
                );
                return self
                    .relocate(expected.as_deref(), match_local.zip(approved_spec))
                    .await;
            }
            CheckGuest {} => {
                self.settings().require_current_installation()?;
                return Ok(json!(self.check_guest().await?));
            }
            CheckGraphics { blender, preview } => {
                self.settings().require_current_installation()?;
                return Ok(json!(self.check_graphics(blender, preview).await?));
            }
            Revision => return Ok(json!(self.revision())),
            Portrait { avatar } => return Ok(json!(kithrail_avatar::portrait(&avatar)?)),
            Identity => return Ok(json!(self.db.identity().device())),
            InspectRepository { root } => {
                return Ok(json!(kithrail_project::inspect(&root).await?));
            }
            InspectRevisions {
                project,
                spec,
                offset,
            } => {
                return self.local_revisions(&project, &spec, offset, None).await;
            }
            UpdateRevisions {
                project,
                spec,
                expected,
            } => {
                return self
                    .local_revisions(&project, &spec, 0, Some(&expected))
                    .await;
            }
            PreviewRepository {
                root,
                spec,
                filter,
                expected,
            } => {
                let (_, tree) = self.guided_repository(root, &spec, expected).await?;
                return Ok(serde_json::to_value(tree.access_page(&filter)?)?);
            }
            ImportRepository {
                root,
                spec,
                expected,
            } => {
                let (roots, tree) = self.guided_repository(root, &spec, expected).await?;
                let mut a = Assignment::new(spec.clone());
                a.roots = roots;
                let p = self.create_scoped(a, &[], vec![])?;
                return Ok(json!({"project":p,"files":tree.files.len(),"bytes":tree.total}));
            }
            CreateExample => return self.create_example(None),
            CreateTeamExample { providers } => return self.create_example(Some(&providers)),
            LocalTemplate { preset } => return Ok(json!(preset.spec()?)),
            PreviewCheckouts { input } => return Ok(json!(input.preview().await?)),
            ConnectCheckouts { input, expected } => {
                let preview = input.preview().await?;
                preview.confirm(&expected)?;
                let mut assignment = Assignment::new(preview.spec);
                assignment.roots = preview.roots;
                let project = self.create_scoped(assignment, &[], vec![])?;
                return Ok(json!({"project":project,"files":preview.files,"bytes":preview.bytes}));
            }
            KithrailTemplate { proposal } => {
                return Ok(json!(kithrail_project::kithrail_template(proposal)?));
            }
            GameTemplate => return Ok(json!(kithrail_project::Preset::GamePilot.spec()?)),
            Create { spec } => {
                let p = self.db.create(spec)?;
                self.bump(&p);
                return Ok(json!({"project":p}));
            }
            UpdateProject {
                project,
                spec,
                expected,
            } => {
                spec.require_pinned()?;
                // Even an identical Project event would clear the shared
                // snapshot, publication history, intake and renewal grants.
                // Older clients can repeat an acknowledged save. Preserve
                // their successful response after checking the current grant,
                // revision and original example, without emitting an event.
                if self.editable_spec(&project, &expected)? == spec {
                    return Ok(json!({"ok":true}));
                }
                self.event(
                    &project,
                    Action::Project {
                        spec: Box::new(spec),
                        previous: Some(expected),
                    },
                )?;
                self.interrupt_obsolete(&project);
            }
            Objective {
                project,
                title,
                priority,
                from_baseline,
                goal,
            } => {
                let id = id();
                let policy = if let Some(input) = goal {
                    input.resolve(&self.access(&project)?.spec)?
                } else {
                    None
                };
                let action = goals::objective(id.clone(), 1, title, priority, policy);
                if let Some(source) = from_baseline {
                    self.baseline_objective(&project, action, &source)?;
                } else {
                    self.event(&project, action)?;
                }
                self.state.lock().interrupt_discovery(&project);
                return Ok(json!({"objective":id}));
            }
            Steer {
                project,
                objective,
                revision,
                title,
                goal,
            } => {
                let v = self.access(&project)?;
                ensure!(
                    self.db
                        .charter(&project)?
                        .current()
                        .grant(&self.db.identity().id(), now())?
                        .maintain(),
                    "requires a maintainer"
                );
                let o = v.objectives.get(&objective).context("unknown objective")?;
                require_open_exercise(&v)?;
                let policy = match goal {
                    Some(input) => input.resolve(&v.spec)?,
                    None => {
                        let current = v.goals.get(&objective);
                        if let Some(g) = current {
                            goals::check_admission(g, &v.spec)?;
                        }
                        current.cloned()
                    }
                };
                ensure!(
                    o.revision == revision,
                    "objective changed. Reopen its current revision before editing"
                );
                ensure!(
                    !title.trim().is_empty()
                        && title.len() <= 16384
                        && !v.objectives.values().any(|other| other.id != objective
                            && other.title.trim().eq_ignore_ascii_case(title.trim())),
                    "invalid or duplicate objective"
                );
                for t in v
                    .tasks
                    .values()
                    .filter(|t| t.objective == objective && t.revision == o.revision)
                {
                    self.interrupt_task(&project, &t.id, "Checkpointed for a revised objective.")?;
                }
                self.event(
                    &project,
                    goals::objective(
                        objective,
                        o.revision.checked_add(1).context("too many revisions")?,
                        title,
                        Priority::Directed,
                        policy,
                    ),
                )?;
                self.interrupt_obsolete(&project);
            }
            Plan {
                project,
                objective,
                revision,
                tasks,
            } => {
                self.event(
                    &project,
                    Action::Plan {
                        objective,
                        revision,
                        tasks,
                    },
                )?;
                self.interrupt_obsolete(&project);
            }
            Mention {
                project,
                task,
                round,
                target,
                text,
            } => {
                self.event(
                    &project,
                    Action::Mention {
                        task,
                        round,
                        target,
                        text,
                    },
                )?;
            }
            Respond {
                project,
                request,
                text,
            } => {
                self.event(
                    &project,
                    Action::Advice {
                        request,
                        agent: None,
                        text,
                    },
                )?;
            }
            Audience => return Ok(json!(self.db.audience()?)),
            Announce { expected, text } => {
                let projects = self.db.announce(&expected, text)?;
                for p in &projects {
                    self.bump(p);
                }
                return Ok(json!({"projects":projects}));
            }
            Message {
                project,
                channel,
                text,
            } => {
                let text = if let Channel::Direct(to) = &channel {
                    ensure!(
                        !text.trim().is_empty() && text.len() <= 12000,
                        "invalid direct message"
                    );
                    let ch = self.db.charter(&project)?;
                    self.db.identity().direct(
                        &project,
                        &ch.current().grant(to, now())?.device,
                        &text,
                    )?
                } else {
                    text
                };
                self.event(
                    &project,
                    Action::Message {
                        channel,
                        agent: None,
                        text,
                    },
                )?;
            }
            Note { project, note } => {
                self.event(&project, Action::Knowledge { note })?;
            }
            Answer {
                project,
                task,
                round,
                question,
                text,
            } => {
                self.event(
                    &project,
                    Action::Answer {
                        task,
                        round,
                        question,
                        text,
                    },
                )?;
                self.interrupt_obsolete(&project);
            }
            Reopen {
                project,
                task,
                round,
                accepted,
                reason,
            } => {
                self.event(
                    &project,
                    Action::Reopen {
                        task,
                        round,
                        accepted,
                        reason,
                    },
                )?;
                self.interrupt_obsolete(&project);
            }
            Cancel {
                project,
                task,
                round,
            } => {
                ensure!(
                    self.access(&project)?
                        .tasks
                        .get(&task)
                        .is_some_and(|t| t.round == round && !t.cancelled && t.accepted.is_none()),
                    "task changed. Review it before cancelling"
                );
                ensure!(
                    self.db
                        .charter(&project)?
                        .current()
                        .grant(&self.db.identity().id(), now())?
                        .maintain(),
                    "requires a maintainer"
                );
                self.interrupt_task(&project, &task, "Cancelled by maintainer.")?;
                self.event(&project, Action::Cancel { task, round })?;
            }
            VisualAssessment {
                project,
                candidate,
                proofs,
                approve,
                evidence,
            } => {
                let v = self.access(&project)?;
                self.verify(
                    &v,
                    v.candidates.get(&candidate).context("unknown candidate")?,
                )?;
                self.event(
                    &project,
                    Action::VisualAssessment {
                        candidate,
                        proofs,
                        approve,
                        evidence,
                    },
                )?;
            }
            Permit { project, candidate } => {
                self.event(&project, Action::Permit { candidate })?;
            }
            Pause { project, paused } => {
                let affected = if let Some(p) = project {
                    self.event(&p, Action::Pause { paused })?;
                    vec![p]
                } else {
                    let owned = self.db.pause_owned(paused)?;
                    for p in &owned {
                        self.bump(p);
                    }
                    owned
                };
                for p in &affected {
                    self.interrupt_obsolete(p);
                }
                return Ok(json!({"projects":affected}));
            }
            StopLocal => self.stop_local()?,
            RetryReview {
                project,
                candidate,
                agent,
                expected,
            } => self.retry_review(&project, &candidate, &agent, &expected)?,
            ReviewGroups {
                project,
                proposal,
                confirm,
            } => return self.review_groups(&project, proposal, confirm),
            PreviewCompute { request } => return self.preview_compute(request),
            OfferCompute { request, approval } => return self.offer_compute(request, &approval),
            EndOffer => self.end_offer("Ended by device owner")?,
            OfferStatus => return self.offer_status(),
            VerifyHoldings { project } => {
                self.access(&project)?;
                let token = self.state.lock().configuration.child_token();
                let db = self.db.clone();
                let stop = self.stop.clone();
                let result = tokio::task::spawn_blocking(move || {
                    kithrail_sync::verify_holdings(&db, &project, || {
                        token.is_cancelled() || stop.is_cancelled()
                    })
                })
                .await?;
                self.bump("");
                return Ok(json!(result?));
            }
            Contribute {
                settings,
                limits,
                expected,
            } => self.contribution(settings, limits, expected)?,
            Thread {
                project,
                channel,
                before,
            } => {
                return Ok(json!(self.messages(
                    &self.access(&project)?,
                    Some(&channel),
                    before.as_deref()
                )?));
            }
            Decisions { project, before } => {
                return Ok(json!(records::decisions(
                    &self.access(&project)?,
                    before.as_deref()
                )?));
            }
            Decision { project, id } => {
                return Ok(json!(
                    self.access(&project)?
                        .knowledge
                        .get(&id)
                        .context("decision unavailable")?
                ));
            }
            Symbols {
                project,
                spec,
                query,
            } => return self.search_symbols(&project, spec.as_deref(), &query).await,
            Search {
                project,
                query,
                decisions_only,
            } => {
                let v = self.access(&project)?;
                let hits = if decisions_only {
                    self.db.search_notes(&v, &query, 32768)?
                } else {
                    self.db.search(&project, &query, 32768)?
                };
                let matches = hits.into_iter().map(|hit|
                    json!({"id":hit.id,"title":hit.title,"text":hit.text,"decision":v.knowledge.contains_key(&hit.id)})
                ).collect::<Vec<_>>();
                return Ok(json!(matches));
            }
            FinishExample {
                project,
                candidate,
                output,
            } => {
                return self.finish_example(&project, &candidate, &output);
            }
            Adoption {
                project,
                candidate,
                expected,
            } => {
                let v = self.access(&project)?;
                let charter = self.db.charter(&project)?;
                let policy = charter.current();
                let node = self.db.identity().id();
                ensure!(
                    node == policy.publisher
                        && policy.grant(&node, now())?.trusted
                        && !v.paused
                        && !v.spec.publish
                        && self.db.pending(&project)? == 0,
                    "only the trusted publisher can reconcile an active proposal"
                );
                let c = v.candidates.get(&candidate).context("unknown candidate")?;
                ensure!(
                    v.winner(&c.task)
                        .is_some_and(|winner| winner.id == candidate)
                        && c.staged.is_empty(),
                    "this proposal has not won approval"
                );
                self.verify(&v, c)?;
                let cs = self.load_change(&v, c)?;
                let assignment = self.assigned(&v)?;
                ensure!(
                    !assignment.replicated_input,
                    "this requires local checkouts"
                );
                let revision = self.state.lock().configuration.child_token();
                let tree = self.tree(&v).await?;
                let commits = cs.external_commits(&tree, &assignment.roots).await?;
                ensure!(
                    !revision.is_cancelled() && self.access(&project)?.spec == v.spec,
                    "permissions or revisions changed"
                );
                if let Some(expected) = expected {
                    ensure!(
                        commits == expected,
                        "branch tips changed. Inspect committed changes again"
                    );
                    self.record_integration(
                        &v,
                        c,
                        cs.summary,
                        Action::Adopt {
                            candidate: candidate.clone(),
                            commits: commits.clone(),
                        },
                    )?;
                    self.interrupt_obsolete(&project);
                }
                return Ok(json!({"commits":commits}));
            }
            req @ (Patch { .. } | SavePatch { .. }) => {
                let (project, candidate, repo, output) = match req {
                    Patch {
                        project,
                        candidate,
                        repo,
                    } => (project, candidate, repo, None),
                    SavePatch {
                        project,
                        candidate,
                        repo,
                        output,
                    } => (project, candidate, repo, Some(output)),
                    _ => unreachable!(),
                };
                let mut v = self.access(&project)?;
                let expected = digest(&v.spec);
                let c = v.candidates.get(&candidate).context("unknown candidate")?;
                // For inspection only, walk a private copy back to the signed
                // candidate base. A settings edit or unverified history gap
                // cannot revive access to an older checkout or snapshot.
                let historical = c.spec != expected;
                if historical {
                    let (base, path) = v.publication_path(&c.spec).context(
                        "the original input revision is outside the verified project history",
                    )?;
                    let retained = v.publication_order.len() - path.len();
                    v.publication_order.truncate(retained);
                    v.spec = base;
                }
                let cs = self.load_change(&v, c)?;
                let token = self.state.lock().configuration.child_token();
                let tree = self.inspection_tree(&v).await?;
                let patch = tokio::time::timeout(
                    std::time::Duration::from_secs(60),
                    cs.patch(&tree, &repo),
                )
                .await??;
                let current = self.access(&project)?;
                ensure!(
                    !token.is_cancelled()
                        && expected == digest(&current.spec)
                        && v.epoch == current.epoch
                        && v.snapshot == current.snapshot,
                    "policy or repository changed"
                );
                let live = current
                    .candidates
                    .get(&candidate)
                    .context("candidate changed")?;
                ensure!(
                    live.artifact == c.artifact && live.spec == c.spec,
                    "candidate changed"
                );
                let gate = live.gate(current.epoch, &current.spec);
                if let Some(output) = output {
                    ensure!(output.is_absolute(), "use an absolute output path");
                    let bytes = kithrail_store::save_private(&output, patch.as_bytes())?;
                    return Ok(
                        json!({"gate":gate,"historical":historical,"revision":cs.bases[&repo],"bytes":bytes,"path":output}),
                    );
                }
                let answer = json!({"repo":repo,"revision":cs.bases[&repo],"artifact":c.artifact,
                    "candidate":candidate,"patch":patch,"gate":gate,"historical":historical});
                ensure!(
                    serde_json::to_vec(&answer)?.len() + 100 < kithrail_protocol::MAX_IPC,
                    "export the artifact for a large patch"
                );
                return Ok(answer);
            }
            SaveDocument {
                project,
                candidate,
                output,
            } => {
                ensure!(
                    output.is_absolute()
                        && !output.try_exists()?
                        && output.extension().is_some_and(|e| e == "txt"),
                    "choose a new absolute .txt filename"
                );
                let view = self.access(&project)?;
                let result = view
                    .candidates
                    .get(&candidate)
                    .context("unknown candidate")?;
                let task = &view.tasks[&result.task];
                ensure!(
                    view.spec.repos.is_empty()
                        && result.changes.is_empty()
                        && task.accepted.as_ref() == Some(&candidate)
                        && view.state(task, now()) == State::Completed
                        && result.gate(view.epoch, &view.spec) == Gate::Published,
                    "choose a current approved document"
                );
                self.verify(&view, result)?;
                let document = self.load_change(&view, result)?;
                let bytes = kithrail_store::save_private(&output, document.summary.as_bytes())?;
                return Ok(
                    json!({"candidate":candidate,"artifact":result.artifact,"path":output,"bytes":bytes}),
                );
            }
            Export {
                project,
                object,
                output,
            } => {
                self.access(&project)?;
                ensure!(
                    output.is_absolute() && !output.try_exists()?,
                    "specify a new absolute output path"
                );
                ensure!(
                    self.db.references(&project)?.contains(&object),
                    "artifact is not linked"
                );
                let bytes = self.db.get(&project, &object)?;
                kithrail_store::save_private(&output, bytes.as_slice())?;
                return Ok(json!({"object":object,"path":output,"bytes":bytes.len()}));
            }
            Evidence {
                project,
                object,
                inspect,
            } => {
                let view = self.access(&project)?;
                ensure!(
                    self.db.references(&project)?.contains(&object),
                    "artifact is not linked"
                );
                let bytes = self.db.get(&project, &object)?;
                ensure!(
                    bytes.len() <= 12 * 1024 * 1024,
                    "inspect this artifact with a local export"
                );
                let report: Value = serde_json::from_slice(&bytes).context("not a JSON report")?;
                if !inspect {
                    return Ok(report);
                }
                let validation = if report.get("status").is_some() {
                    Some(inspect_receipt(&view, &object, &bytes)?)
                } else if let Some((id, run)) = view
                    .reproductions
                    .iter()
                    .find(|(_, r)| r.findings.iter().any(|f| f.observation.proof == object))
                {
                    let f = run
                        .findings
                        .iter()
                        .find(|f| f.observation.proof == object)
                        .context("missing witness")?;
                    let problem = self
                        .verify_witness(&view, &view.candidates[id])
                        .err()
                        .map(|e| e.to_string())
                        .or_else(|| match f.observation.result {
                            ObservationResult::Passed => None,
                            ObservationResult::Failed(_) if f.matched() => {
                                Some("Independent rerun confirmed the original failure.".into())
                            }
                            ObservationResult::Failed(_) => {
                                Some("Independent rerun failed with different output.".into())
                            }
                            ObservationResult::Inconclusive => {
                                Some("Independent rerun could not establish a cause.".into())
                            }
                        });
                    return Ok(
                        json!({"report":report["report"],"validation":{"witness":run.event,
                        "original":report["original"],"problem":problem}}),
                    );
                } else {
                    None
                };
                return Ok(json!({"report":report,"validation":validation}));
            }
            Invite {
                project,
                grant,
                ttl,
            } => {
                let invite = self.db.invite(&project, grant, ttl)?;
                self.bump(&project);
                self.interrupt_obsolete(&project);
                let ticket = self
                    .peer
                    .as_ref()
                    .map(|p| p.address(&project).to_ticket())
                    .transpose()?;
                return Ok(
                    json!({"owner":self.db.identity().id(),"invite":invite,"ticket":ticket}),
                );
            }
            Join {
                owner,
                invite,
                ticket,
            } => {
                let contact = ticket.as_deref().map(Address::from_ticket).transpose()?;
                let project = self.db.join_checked(&owner, &invite, |charter| {
                    if let Some(address) = &contact {
                        let policy = charter.current();
                        ensure!(
                            address.project == policy.project,
                            "ticket is for another project"
                        );
                        ensure!(
                            address.addr.id.to_string()
                                == policy.grant(&owner, now())?.device.endpoint,
                            "invitation contact must be the verified owner"
                        );
                        if let Some(peer) = &self.peer {
                            peer.check_contact(address)?;
                        }
                    }
                    Ok(())
                })?;
                if let (Some(peer), Some(address)) = (&self.peer, contact) {
                    peer.pair(&address)?;
                }
                self.bump(&project);
                return Ok(json!({"project":project}));
            }
            Revoke { project, device } => {
                self.db.revoke(&project, &device)?;
                self.bump(&project);
                self.interrupt_obsolete(&project);
            }
            Ticket { project } => {
                self.access(&project)?;
                return Ok(json!(
                    self.peer
                        .as_ref()
                        .context("network disabled")?
                        .address(&project)
                        .to_ticket()?
                ));
            }
            Pair { ticket } => {
                let address = Address::from_ticket(&ticket)?;
                return Ok(json!({"received":self.sync_one(&address).await?}));
            }
            ImportIntroductions => return Ok(json!(self.import_introductions()?)),
            Profile {
                project,
                agent,
                mut profile,
            } => {
                profile.name = profile.name.trim_matches(' ').to_owned();
                ensure!(
                    prompts::full_name(&profile.name),
                    "spell out both a first and a last name, up to 72 bytes"
                );
                let view = self.access(&project)?;
                ensure!(
                    !view.retired_agents.contains_key(&agent)
                        && !incarnation::Registry::load(&self.db)?.retired(&agent),
                    "retired profiles are read-only"
                );
                let mut a = view.agents.get(&agent).context("missing profile")?.clone();
                ensure!(
                    a.node == self.db.identity().id(),
                    "profile belongs to another node"
                );
                // Legacy editors can omit a personality. Preserve the
                // model's original choice when editing a name or portrait.
                profile.personality = a.profile.personality.clone().or(profile.personality);
                a.profile = profile.clone();
                a.check()?;
                self.db
                    .set_local(&workflow::profile_key(&agent), &profile)?;
                for p in self.db.projects()? {
                    if let Ok(v) = self.access(&p)
                        && let Some(prior) = v.agents.get(&agent)
                    {
                        let mut scoped = prior.clone();
                        scoped.profile = profile.clone();
                        self.event(&p, Action::Profile { agent: scoped })?;
                    }
                }
            }
            SetupEnvironment {
                project,
                roots,
                replicated,
                approved_spec,
                expected_limits,
                validation,
                while_active,
            } => {
                self.setup_local(
                    &project,
                    LocalScope {
                        roots,
                        replicated,
                        approved_spec,
                        expected_limits,
                        validation,
                        recommended: false,
                    },
                    while_active,
                    vec![],
                )
                .await?;
            }
            SetupLocal {
                project,
                roots,
                replicated,
                approved_spec,
                expected_limits,
                validation,
                drafts,
                while_active,
                mut options,
            } => {
                // Preserve the explicit legacy document grant. The default
                // worker uses the same matching as any other selection.
                if drafts && options.skills.is_empty() {
                    options.skills.insert("classify".into());
                }
                if drafts {
                    options.skills.insert("draft".into());
                }
                self.setup_local(
                    &project,
                    LocalScope {
                        roots,
                        replicated,
                        approved_spec,
                        expected_limits,
                        validation,
                        recommended: false,
                    },
                    Some(while_active),
                    vec![options],
                )
                .await?;
            }
            SetupTeam {
                project,
                roots,
                replicated,
                approved_spec,
                expected_limits,
                validation,
                while_active,
                team,
            } => {
                ensure!(!team.is_empty(), "choose at least one model");
                self.setup_local(
                    &project,
                    LocalScope {
                        roots,
                        replicated,
                        approved_spec,
                        expected_limits,
                        validation,
                        recommended: true,
                    },
                    Some(while_active),
                    team,
                )
                .await?;
            }
            ProjectFocus { preview } => return self.project_focus(preview),
            SetProjectFocus { expected, policy } => return self.set_focus(expected, policy),
            ModelLicenses { project } => return self.license_policy(project.as_deref()),
            SetModelLicenses {
                project,
                expected,
                allowed,
            } => {
                return self
                    .set_licenses(project.as_deref(), expected, allowed)
                    .await;
            }
            SetModelTrials {
                project,
                expected,
                policy,
            } => return self.set_trials(&project, &expected, policy),
            ChangeTrial { project, change } => return self.change_trial(&project, change),
            RetestLocal {
                project,
                expected,
                test,
            } => return self.change_retest(&project, &expected, test),
            ModelTrials { project } => {
                return self.trial_report(&self.access(&project)?, &self.settings());
            }
            TrialTerms { model } => return self.trial_terms(&model),
            #[cfg(windows)]
            OllamaTerms { .. } | InspectOllama { .. } | ImportOllama { .. } => bail!(
                "Ollama imports require an isolated inference worker on a Linux or macOS peer"
            ),
            #[cfg(unix)]
            OllamaTerms {
                library,
                reference,
                expected,
            } => return self.ollama_terms(library, reference, expected).await,
            #[cfg(unix)]
            InspectOllama { library } => return self.inspect_ollama(library).await,
            #[cfg(unix)]
            ImportOllama {
                library,
                reference,
                expected,
                accept_license,
                quota_mib,
            } => {
                return self
                    .import_ollama(library, reference, expected, accept_license, quota_mib)
                    .await;
            }
            TestOllama { model } => return self.test_ollama(&model).await,
            InspectCargo { project, locks } => {
                return self.inspect_cargo(&self.access(&project)?, &locks).await;
            }
            PrepareCargo {
                project,
                locks,
                id,
                quota_mib,
            } => {
                return self
                    .prepare_cargo(&self.access(&project)?, &locks, &id, quota_mib)
                    .await;
            }
            RemoveCargo { project, id } => {
                self.access(&project)?;
                self.remove_cargo(&project, &id)?;
            }
            CancelInstall { id } => self.cancel_install(&id)?,
            CodexLogin => self.change_login(false).await?,
            CursorAuth { request } => return self.cursor_access(request).await,
            CodexLogout => self.change_login(true).await?,
            CancelLogin => self.cancel_login(),
            ProviderModels { source } => return self.provider_models(&source).await,
            SetupProvider { project, options } => self.setup_provider(&project, options).await?,
            BillingHistory { account, before } => {
                return Ok(json!(self.db.billing_history(&account, before)?));
            }
            Account { account } => return self.account_status(&account),
            Withdraw { account } => self.withdraw_account(&account)?,
            AuthorizeProvider {
                source,
                payment,
                allowance,
                unused_only,
            } => self.authorize(source, payment, allowance, unused_only)?,
            Settings => return Ok(json!(self.settings())),
            Configure { settings } => self.configure(*settings)?,
            Baseline { project } => {
                self.settings().require_current_installation()?;
                self.start_baseline(&self.access(&project)?)?
            }
            BenchmarkModel {
                project,
                binding,
                review,
            } => {
                self.settings().require_current_installation()?;
                let suite = if review {
                    benchmark::Suite::Review
                } else {
                    benchmark::Suite::General
                };
                self.start_benchmark(&self.access(&project)?, &binding, suite)?
            }
            BenchmarkEdits { project, binding } => {
                self.settings().require_current_installation()?;
                self.start_benchmark(&self.access(&project)?, &binding, benchmark::Suite::Edits)?
            }
            Detach { project, binding } => self.detach(&project, binding.as_deref())?,
            Assign {
                project,
                roots,
                replicated,
            } => self.enable_assignment(&project, roots, replicated)?,
            PreviewShare {
                project,
                expected,
                query,
                offset,
            } => {
                return self
                    .preview_share(&project, expected.as_deref(), &query, offset)
                    .await;
            }
            Share { project, expected } => {
                return Ok(json!(self.share(&project, expected.as_deref()).await?));
            }
            Refresh { project } => {
                self.access(&project)?;
                let mut state = self.state.lock();
                let routes = state
                    .settings
                    .bindings
                    .values()
                    .filter(|b| b.projects.contains(&project))
                    .flat_map(|b| {
                        [
                            format!("provider/{}", b.id),
                            format!("interrupted-connect/{}", b.id),
                        ]
                    })
                    .collect::<std::collections::BTreeSet<_>>();
                state
                    .retry
                    .retain(|k, _| !k.starts_with(&format!("{project}/")) && !routes.contains(k));
                drop(state);
                self.bump(&project);
            }
            Allowance { account, allowance } => {
                self.db.configure_allowance(&account, allowance)?;
                self.bump("");
            }
            Settle {
                account,
                reservation,
                actual,
            } => self.settle_account(&account, &reservation, &actual)?,
            Publisher { project } => {
                let v = self.access(&project)?;
                return Ok(self.publication_info(
                    &v,
                    self.db.charter(&project)?.current(),
                    &self.settings(),
                ));
            }
            PublicationMode {
                project,
                state,
                enabled,
            } => return self.publication_mode(&project, &state, enabled),
            DiscoverPublisher {
                project,
                state,
                app,
            } => return self.discover_publisher(&project, &state, app).await,
            InspectPublisher {
                enrollment,
                approval,
            } => {
                return self
                    .inspect_publisher(enrollment, approval.as_deref())
                    .await;
            }
            WithdrawPublisher { project } => return self.withdraw_publisher(&project),
            Authority {
                project,
                state,
                publisher,
                enabled,
                previous_access_removed,
            } => {
                return self.change_publisher(
                    &project,
                    &state,
                    publisher,
                    enabled,
                    previous_access_removed,
                );
            }
            Backup { path } => {
                ensure!(path.is_absolute(), "absolute backup path required");
                self.db.backup(&path)?;
            }
            Shutdown => self.stop.cancel(),
        }
        Ok(json!({"ok":true}))
    }

    async fn handle(self: &Arc<Self>, stream: &mut ControlStream) -> Result<Value> {
        #[cfg(unix)]
        ensure!(
            stream.peer_cred()?.uid() == unsafe { libc::geteuid() },
            "wrong local user"
        );
        let intent = tokio::time::timeout(Duration::from_secs(5), async {
            let len = stream.read_u32().await? as usize;
            ensure!(len <= kithrail_protocol::MAX_IPC, "request too large");
            let mut bytes = vec![0; len];
            stream.read_exact(&mut bytes).await?;
            Ok::<Control, anyhow::Error>(serde_json::from_slice(&bytes)?)
        })
        .await??;
        self.control(intent).await
    }

    pub async fn serve(self: Arc<Self>) -> Result<()> {
        #[cfg(windows)]
        let mut listener = kithrail_protocol::pipe::Listener::bind(&self.home)?;
        #[cfg(unix)]
        let (listener, path) = {
            let path = self.home.join("control.sock");
            if let Ok(md) = path.symlink_metadata() {
                ensure!(
                    md.file_type().is_socket(),
                    "unexpected file at control socket"
                );
                ensure!(
                    std::os::unix::net::UnixStream::connect(&path).is_err(),
                    "daemon already running"
                );
                fs::remove_file(&path)?;
            }
            let listener = UnixListener::bind(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            (listener, path)
        };
        let worker = tokio::spawn(self.clone().run());
        let clients = Arc::new(tokio::sync::Semaphore::new(32));
        let mut connections = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _=self.stop.cancelled()=>break,
                Some(_)=connections.join_next(),if !connections.is_empty()=>{},
                r=listener.accept()=>{
                    let (mut stream,_)=r?;
                    let Ok(permit)=clients.clone().try_acquire_owned()else{continue};
                    let rt=self.clone();
                    connections.spawn(async move{
                        let _permit=permit;
                        let response=match rt.handle(&mut stream).await{
                            Ok(data)=>json!({"result":data}),
                            Err(error)=>json!({"error":error.to_string()}),
                        };
                        let buf=serde_json::to_vec(&response).unwrap_or_default();
                        let frame=kithrail_protocol::frame(&buf,kithrail_protocol::MAX_IPC).unwrap_or_else(|_|kithrail_protocol::frame(br#"{"error":"response is too large"}"#,1024).unwrap());
                        let _=tokio::time::timeout(Duration::from_secs(15),async{
                            stream.write_all(&frame).await?;
                            #[cfg(windows)]
                            stream.read_u8().await?;
                            Ok::<(),std::io::Error>(())
                        }).await;
                    });
                }
            }
        }
        drop(listener);
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while connections.join_next().await.is_some() {}
        })
        .await;
        #[cfg(unix)]
        let _ = fs::remove_file(path);
        worker.await??;
        Ok(())
    }
}
