//! Local node service and administrative client. Private keys never pass
//! through the dashboard or the replicated event protocol.
#[cfg(unix)]
use std::fs::OpenOptions;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
mod accounts;
mod adoption;
mod concurrency;
mod connect;
mod contribution;
mod cursor_auth;
mod desktop_network;
mod enrollment;
mod farm;
mod fleet;
mod focus;
mod intake;
mod maintenance;
mod model_trials;
mod objective;
mod public_work;
mod recovery;
mod rewards;
mod supervise;
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use kithrail_core::{Priority, ProjectSpec, valid_name};
use kithrail_identity::{Identity, vault_delete, vault_set};
use kithrail_inference::{Worker, WorkerConfig, catalog};
use kithrail_protocol::{home, rpc};
use kithrail_runtime::Runtime;
use kithrail_store::Store;
use kithrail_sync::Peer;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(
    name = "kithraild",
    version,
    about = "Kithrail node daemon and private control client"
)]
struct Args {
    #[arg(long, global = true, env = "KITHRAIL_HOME")]
    home: Option<PathBuf>,
    /// Explicit 0600 recovery file for a dedicated headless or test installation.
    #[arg(long, global = true, env = "KITHRAIL_KEY_FILE")]
    key_file: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}
#[derive(Clone, Copy, clap::ValueEnum)]
enum ClaudeCodeAction {
    Status,
    Login,
    Logout,
}
#[derive(Subcommand)]
enum PublisherAction {
    /// Local status and current authority state ID. No credential or network access.
    Show { project: String },
    /// Revise the project specification. Requires fresh local input approval.
    Mode {
        project: String,
        #[arg(long)]
        state: String,
        #[arg(long, required = true, action=clap::ArgAction::Set)]
        enabled: bool,
    },
    /// Sign the publisher assignment as owner. Defaults to publication disabled.
    Designate {
        project: String,
        node: String,
        #[arg(long)]
        state: String,
        #[arg(long)]
        allow_github: bool,
        #[arg(long)]
        previous_access_removed: bool,
    },
    /// Look up IDs, visibility and required check Apps on the designated
    /// publisher. This performs a read-only inspection and installs no grant.
    Discover {
        project: String,
        /// Current state ID from publisher show.
        #[arg(long)]
        state: String,
        #[arg(long)]
        app_id: u64,
        #[arg(long)]
        installation_id: u64,
        /// Proposed local grant expiry as a Unix timestamp.
        #[arg(long)]
        expires: u64,
    },
    /// Check branch protections and pinned bases with a read-only GitHub installation token.
    Inspect { enrollment: PathBuf },
    /// Grant local standing publication after a second live inspection of the exact scope.
    Enable {
        enrollment: PathBuf,
        #[arg(long)]
        approval: String,
    },
    /// Immediately revoke local publication for this project, retaining the key and other grants.
    Withdraw { project: String },
}
#[derive(Subcommand)]
enum CargoAction {
    /// Omit lock paths to list approved inputs. Include them to print the plan and its ID.
    Inspect { project: String, locks: Vec<String> },
    /// Download the inspected plan once. The explicit allowance includes index data.
    Prepare {
        project: String,
        #[arg(long)]
        id: String,
        #[arg(long)]
        quota_mib: u32,
        #[arg(required = true)]
        locks: Vec<String>,
    },
    /// Drop this installation. Archives referenced by another project are retained.
    Remove {
        project: String,
        #[arg(long)]
        id: String,
    },
}
#[derive(Subcommand)]
enum Licenses {
    /// Show the policy, its revision and blocked weights. Omit --project for this computer.
    Show {
        #[arg(long)]
        project: Option<String>,
    },
    /// Replace the entire allowlist. Project revisions require the existing publishing authority.
    Set {
        #[arg(long)]
        project: Option<String>,
        /// Revision printed by 'licenses show' for the same scope.
        #[arg(long)]
        expected: String,
        /// Repeat for each permitted SPDX license identifier.
        #[arg(
            long,
            required_unless_present = "deny_all",
            conflicts_with = "deny_all"
        )]
        allow: Vec<String>,
        /// Explicitly disable all local weights in this scope.
        #[arg(long)]
        deny_all: bool,
    },
}
impl Licenses {
    fn request(self) -> Result<Value> {
        Ok(match self {
            Self::Show { project } => json!({"op":"model_licenses","project":project}),
            Self::Set {
                project,
                expected,
                allow,
                deny_all,
            } => {
                ensure!(
                    deny_all == allow.is_empty(),
                    "List licenses or pass --deny-all"
                );
                let allowed: Vec<_> = allow
                    .iter()
                    .map(|s| kithrail_core::ModelLicense::parse(s))
                    .collect::<Result<_>>()?;
                json!({"op":"set_model_licenses","project":project,"expected":expected,"allowed":allowed})
            }
        })
    }
}

fn require_local_license(
    dir: &Path,
    key: Option<&Path>,
    model: &kithrail_inference::Model,
) -> Result<()> {
    use kithrail_core::{ModelLicense, ModelLicenses};
    let path = dir.join("organization.sqlite");
    let allowed = if !path.try_exists()? {
        ModelLicenses::default()
    } else {
        let dir = private_home(dir)?;
        if let Ok(_exclusive) = lock(&dir) {
            Store::read_model_licenses(
                &dir.join("organization.sqlite"),
                &device(&dir, key, false)?,
            )?
        } else {
            let policy = rpc(&dir, &json!({"op":"model_licenses"}))?;
            serde_json::from_value::<ModelLicenses>(policy["node"].clone())
                .context("Cannot verify local license policy")?
        }
    };
    allowed.require(ModelLicense::parse(&model.license)?, "This computer")
}

#[derive(Subcommand)]
enum OllamaAction {
    /// Read local manifests. Inspect each entry's reason or approval fingerprint.
    List {
        /// Ollama models directory containing manifests and blobs.
        #[arg(long, env = "OLLAMA_MODELS")]
        library: Option<PathBuf>,
    },
    /// Display the verified license files for exactly one scanned tag.
    Terms {
        reference: String,
        #[arg(long, env = "OLLAMA_MODELS")]
        library: Option<PathBuf>,
        #[arg(long)]
        expected: String,
    },
    /// Copy just the verified weights. This grants no project access.
    Import {
        /// Exact tag shown by 'ollama list', including its version.
        reference: String,
        #[arg(long, env = "OLLAMA_MODELS")]
        library: Option<PathBuf>,
        /// Exact approval fingerprint from the scan. A different tag requires a fresh review.
        #[arg(long)]
        expected: String,
        /// Confirm the model's license permits your intended use.
        #[arg(long, required = true)]
        accept_license: bool,
        /// Optional extra limit, in MiB. Defaults to the selected model's exact byte count.
        #[arg(long)]
        quota_mib: Option<u32>,
    },
    /// Test a verified model ID in the isolated Rust CPU worker with a fixed prompt.
    Test { model: String },
    /// Display previously imported model IDs, local labels, and cache status.
    Imported,
}

impl OllamaAction {
    fn request(self, dir: &Path) -> Result<Value> {
        match self {
            Self::List { library } => Ok(
                json!({"op":"inspect_ollama","library":library.as_deref().map(absolute).transpose()?}),
            ),
            Self::Terms {
                reference,
                library,
                expected,
            } => Ok(
                json!({"op":"ollama_terms","reference":reference,"expected":expected,"library":library.as_deref().map(absolute).transpose()?}),
            ),
            Self::Import {
                reference,
                library,
                expected,
                accept_license,
                quota_mib,
            } => Ok(json!({
                "op":"import_ollama","library":library.as_deref().map(absolute).transpose()?,
                "reference":reference,"expected":expected,"accept_license":accept_license,"quota_mib":quota_mib,
            })),
            Self::Test { model } => Ok(json!({"op":"test_ollama","model":model})),
            Self::Imported => {
                let status = rpc(dir, &json!({"op":"status"}))?;
                let entries = status["ollama"]
                    .as_object()
                    .context("This daemon has no Ollama catalog")?;
                let installed = status["installed"]
                    .as_array()
                    .context("Cannot inspect the model cache")?;
                let catalog = status["catalog"]
                    .as_array()
                    .context("Missing local model sources")?;
                let models=entries.iter()
                    .filter(|(id,_)|catalog.iter().any(|m|m["name"]==id.as_str() && m["source"].as_str().is_some_and(|s|s.starts_with("ollama:"))))
                    .map(|(id,tag)|json!({"model":id,"reference":tag,"installed":installed.iter().any(|m|m==id)})).collect::<Vec<_>>();
                Ok(json!({"imports":models}))
            }
        }
    }
}
#[derive(Subcommand)]
enum Volunteer {
    /// Inspect an offer. Submit the exact same request with --confirm and the returned approval to start.
    Offer {
        project: String,
        #[arg(long, default_value_t = 60)]
        minutes: u16,
        #[arg(long, default_value_t = 1)]
        cores: u16,
        /// Also allow existing local, free, project-authorized reviewers.
        #[arg(long)]
        review: bool,
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Inspect the running or most recently completed offer on this computer.
    Status,
    /// End the offer and release any interruptible work.
    End,
}
#[derive(Subcommand)]
enum Commands {
    /// Inspect or change node-wide power and peer payload budgets.
    Resources {
        /// Revision reported by resources. Required for a change.
        #[arg(long)]
        expected: Option<String>,
        /// Conservative maximum wall power for the whole computer.
        #[arg(long, requires = "daily_wh", conflicts_with = "no_power_limit")]
        watts: Option<u32>,
        /// Maximum prepaid watt-hours per UTC day.
        #[arg(long, requires = "watts")]
        daily_wh: Option<u32>,
        #[arg(long)]
        no_power_limit: bool,
        /// Aggregate inbound and outbound synchronization payloads.
        #[arg(long, conflicts_with = "no_transfer_limit")]
        peer_mib_per_minute: Option<u32>,
        #[arg(long)]
        no_transfer_limit: bool,
    },
    /// Inspect, pause, resume or permanently retire a local agent across all projects.
    Agent {
        project: String,
        agent: String,
        #[arg(long,default_value="inspect",value_parser=["inspect","pause","resume","retire"])]
        action: String,
        /// Required for changes. Copy the revision from this agent's inspected state.
        #[arg(long)]
        expected: Option<String>,
    },
    /// Inspect local hardware and review a replacement host.
    Machine {
        /// Confirm the inspected replacement without restoring old authorizations.
        #[arg(long, conflicts_with = "track_volume")]
        confirm: Option<String>,
        /// Enable or disable a keyed comparison of the boot volume UUID when supported.
        #[arg(long,action=clap::ArgAction::Set,requires="expected")]
        track_volume: Option<bool>,
        /// Revision from this device's most recent machine report.
        #[arg(long, requires = "track_volume")]
        expected: Option<String>,
    },
    /// Check the evidence and next steps for an objective. Defaults to the most recent one.
    Outcome {
        project: String,
        objective: Option<String>,
        #[arg(long)]
        after: Option<String>,
    },
    /// Catch up on changes across authorized projects. No network or provider calls.
    Recap {
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        include_read: bool,
        /// Use the exact next cursor from the previous page.
        #[arg(long)]
        after: Option<String>,
        /// Mark only the displayed page seen locally, using its revision hash.
        #[arg(long)]
        mark_seen: Option<String>,
    },
    /// Ask for a project review of a failure record, suspending any technical credit.
    ChallengeFinding {
        project: String,
        record: String,
        reason: String,
    },
    /// Record a maintainer decision on a specific challenge. Never changes a check result.
    ResolveFinding {
        project: String,
        record: String,
        challenge: String,
        #[arg(long,action=clap::ArgAction::Set)]
        uphold: bool,
        reason: String,
    },
    /// Read and authenticate all locally retained files for the current project.
    VerifyHoldings {
        project: String,
    },
    /// Allow another review attempt under existing grants, using the hold from review_queue.
    RetryReview {
        project: String,
        candidate: String,
        agent: String,
        #[arg(long)]
        expected: String,
    },
    /// Inspect or update the owner-attested independent reviewer policy.
    ReviewGroups {
        project: String,
        /// Repeat once per independent operator, joining their device IDs with commas.
        #[arg(long, conflicts_with = "ordinary")]
        group: Vec<String>,
        /// A member of an operator group with a conflict of interest.
        #[arg(long, requires = "group")]
        exclude: Vec<String>,
        /// Return to normal agent-level review.
        #[arg(long)]
        ordinary: bool,
        /// Approval returned by previewing this exact policy.
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Lend one idle guest to a signed project snapshot without enabling regular work.
    Volunteer {
        #[command(subcommand)]
        action: Volunteer,
    },
    /// Export or verify a signed observation of project work without a wallet.
    Contribution {
        #[command(subcommand)]
        action: contribution::Action,
    },
    /// Grant or use narrow read-only supervision and an optional emergency stop.
    Supervise {
        #[command(subcommand)]
        action: supervise::Action,
    },
    /// Manage this device's browser-created Cursor SDK key without enabling work.
    CursorAuth {
        #[command(subcommand)]
        action: cursor_auth::Action,
    },
    /// Opt in to private testnet rewards or revoke local pairing. Never accepts a secret.
    Rewards {
        #[command(subcommand)]
        action: rewards::Action,
    },
    /// Read-only agent status across devices approved by one disposable wallet.
    Fleet {
        #[command(subcommand)]
        action: fleet::Action,
    },
    /// Local, revocable dispatch for project-scoped private testnet opportunities.
    Farm {
        #[command(subcommand)]
        action: farm::Action,
    },
    /// Manage opt-in pickup of signed public tasks from approved project owners.
    PublicWork {
        #[command(subcommand)]
        action: public_work::Action,
    },
    /// Generate a device identity and create an encrypted empty organization store.
    Init,
    /// Stay in the foreground. Dashboard clients can detach and reconnect.
    Serve {
        #[arg(long, default_value_t = 0)]
        port: u16,
        #[arg(long)]
        relay: Option<String>,
        #[arg(long, group = "service_transport")]
        offline: bool,
        /// Restrict peer connectivity to this computer for local tests.
        #[arg(long, conflicts_with_all=["offline","relay"])]
        loopback: bool,
        // The dashboard may reconnect, but cannot select new network settings.
        #[arg(long, hide = true, group = "service_transport", conflicts_with_all=["offline","loopback","relay","port","handoff"])]
        resume_network: bool,
        /// Supervise an existing keyring profile only. Specify --home and
        /// either --offline or --resume-network. Never create a new profile.
        #[arg(long, requires="service_transport", conflicts_with_all=["loopback","relay","port","handoff"])]
        existing_profile: bool,
        // Private handshake with a matching desktop. Read the existing key
        // before stopping the old process, without passing it between them.
        #[arg(long, hide = true, conflicts_with_all=["loopback","relay","port"])]
        handoff: Option<String>,
    },
    /// Ask the public Kithrail repository for its latest stable release. Never installs software.
    CheckRelease,
    /// Inspect the installed software and default paths without opening the profile or starting work.
    Doctor {
        #[arg(long)]
        verify: bool,
    },
    /// Inspect a package path change or confirm it while the node is paused.
    Relocate {
        /// ID returned by relocate. Verify guest and model files and use this package.
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Start and discard two empty private VMs on the running node. No project enrollment required.
    CheckGuest,
    /// Render the built-in shelter in a private Godot guest without any project inputs.
    CheckGraphics {
        /// Also round-trip the model through the guest's pinned Blender and compare both renders.
        #[arg(long)]
        blender: bool,
    },
    /// Copy the bundled Linux worker, without any private node data, to a new archive.
    ExportWorker {
        output: PathBuf,
    },
    Status {
        #[arg(long)]
        project: Option<String>,
        /// Include the full criteria and evidence for this task or candidate on a large board.
        #[arg(long)]
        focus: Option<String>,
    },
    Identity,
    /// Submit a JSON command. Omit the argument or use '-' to read stdin.
    Request {
        json: Option<String>,
    },
    /// Preview committed checkouts or connect the reviewed project in proposal mode.
    ConnectProject(connect::Connect),
    /// Preview the node-wide guest limits needed for this project.
    /// Confirm only on a paused node. Does not enable work or downloads.
    FitGuest {
        project: String,
        /// Approval hash from the reviewed preview.
        #[arg(long)]
        expected: Option<String>,
    },
    Create {
        #[arg(long)]
        spec: Option<PathBuf>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value = "")]
        vision: String,
    },
    /// Create a private two-file programming exercise. Does not enroll a worker.
    Example {
        /// Also permit this service in a new paused trial. Repeat for each hosted provider.
        #[arg(long, value_parser=["codex","claude","cursor"])]
        provider: Vec<String>,
    },
    /// Find definitions in this computer's authorized, pinned source files.
    Symbols {
        project: String,
        query: String,
    },
    /// Save the reviewed built-in exercise as an offline Git bundle and record completion.
    FinishExample {
        project: String,
        candidate: String,
        output: PathBuf,
    },
    /// Queue work. Repository objectives can resume a new draft within the same attempt budget.
    Objective(objective::Objective),
    /// Opt in to continuous work from GitHub issues and accepted reviews.
    Intake {
        #[command(subcommand)]
        action: intake::Intake,
    },
    /// Authorize a finite number of optional maintenance suggestions after adoption.
    Maintenance {
        #[command(subcommand)]
        action: maintenance::Maintenance,
    },
    Configure {
        file: PathBuf,
    },
    /// Test committed inputs in the approved VM without starting a model.
    Baseline {
        project: String,
    },
    /// Build a project-specific offline crates.io registry from authorized Cargo.lock files.
    Dependencies {
        #[command(subcommand)]
        action: CargoAction,
    },
    /// Interrupt only the identified local model or dependency installation.
    CancelInstall {
        id: String,
    },
    /// Withdraw a model, or all local execution and checkout grants, from a project.
    Detach {
        project: String,
        #[arg(long)]
        binding: Option<String>,
    },
    Settings,
    /// Show or set the device job limit and per-provider agent limits (1–16).
    Concurrency(concurrency::Concurrency),
    /// Manage signed publication policy and local, expiring GitHub App authority.
    Publisher {
        #[command(subcommand)]
        action: PublisherAction,
    },
    /// Manage this computer’s provider allowances and pending charges.
    Account {
        #[command(subcommand)]
        action: accounts::Account,
    },
    /// Grant a verified device membership and output a private invitation.
    Invite(enrollment::Invite),
    /// Accept a private invitation from a separately verified owner.
    Join(enrollment::Join),
    /// Inspect the inputs and project policy before granting local access.
    Scope {
        project: String,
    },
    /// Authorize a reviewed project environment and optional local workers.
    Enroll(enrollment::Enroll),
    /// List the exact files and recipients locally. Filters only affect this listing.
    PreviewShare {
        project: String,
        #[arg(long, default_value = "")]
        query: String,
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long)]
        expected: Option<String>,
    },
    /// Share the full pinned input snapshot with all approved project members.
    Share {
        project: String,
        /// Refuse if the preview ID, project membership or file inventory changed.
        #[arg(long)]
        expected: Option<String>,
    },
    /// Revoke a project device and rotate project encryption keys.
    Revoke {
        project: String,
        #[arg(long)]
        device: String,
    },
    Ticket {
        project: String,
    },
    Pair {
        ticket: String,
    },
    /// Emergency local stop. Does not stop synchronization.
    Stop,
    Shutdown,
    /// Write a reviewable binary-capable Git patch without applying it.
    Patch {
        project: String,
        candidate: String,
        repo: String,
        output: PathBuf,
    },
    /// Inspect an already committed proposal, or record it after checking the preview.
    Adoption {
        project: String,
        candidate: String,
        /// Approval from the inspected commits. Omit to preview without recording.
        #[arg(long)]
        approval: Option<String>,
    },
    /// Write a current approved document to a new private plain text file.
    Document {
        project: String,
        candidate: String,
        output: PathBuf,
    },
    /// Export an authorized report or artifact to a new private file.
    Export {
        project: String,
        object: String,
        output: PathBuf,
    },
    Backup {
        output: PathBuf,
    },
    /// Restore into an empty installation with its original recovery key.
    Restore {
        backup: PathBuf,
        /// After verification, save this recovery seed in the empty profile's system credential store.
        #[arg(long, conflicts_with = "key_file")]
        recovery_key: Option<PathBuf>,
    },
    /// Check an encrypted backup and its key without installing or starting it.
    VerifyBackup {
        backup: PathBuf,
    },
    /// Export the device recovery seed to a new private file for offline storage.
    Recovery {
        output: PathBuf,
    },
    /// Read an API key or GitHub App PEM from stdin. No secrets in arguments.
    Credential {
        alias: String,
        #[arg(long)]
        delete: bool,
        /// Refuse to replace a credential saved under the same alias.
        #[arg(long, conflicts_with = "delete")]
        create_only: bool,
    },
    /// Check the Codex App Server handshake without starting a generation.
    CodexStatus {
        executable: PathBuf,
        login_home: PathBuf,
    },
    /// Manage only this profile's Claude Code subscription login. No project or usage grant.
    ClaudeCode {
        #[arg(value_enum)]
        action: ClaudeCodeAction,
    },
    /// Preview personal model introductions while paused. Each new profile uses one included turn.
    Introduce {
        project: String,
        #[arg(value_parser=["claude","codex"])]
        provider: String,
        /// Restrict to one listed model. Otherwise preview every missing included model.
        #[arg(long)]
        model: Option<String>,
        /// Exact hash from the preview, including device, scope and selected models.
        #[arg(long)]
        expected: Option<String>,
        /// Confirm included usage only and, for Claude Code, that usage credits are disabled.
        #[arg(long, requires = "expected")]
        confirm_included: bool,
        /// Revisit only pending introductions, choosing a new full name without changing the portrait.
        #[arg(long)]
        rename_pending: bool,
    },
    Catalog,
    /// Control this computer's project focus and mix of work.
    Focus {
        #[command(subcommand)]
        action: focus::Focus,
    },
    /// Inspect or change open-weight license restrictions on this node or a shared project.
    Licenses {
        #[command(subcommand)]
        action: Licenses,
    },
    /// Manage optional background GGUF comparisons and inspect signed project reports.
    ModelTrials {
        #[command(subcommand)]
        action: model_trials::Action,
    },
    /// Import local Ollama weights into the native Rust runtime without an Ollama service.
    Ollama {
        #[command(subcommand)]
        action: OllamaAction,
    },
    /// Explicitly provision signed catalog weights within this transfer budget.
    Provision {
        #[arg(long, default_value = "qwen3-0.6b-q8")]
        model: String,
        #[arg(long)]
        quota_mib: u32,
        /// Use an offline GGUF verified against the signed catalog. No downloads.
        #[arg(long)]
        from_file: Option<PathBuf>,
    },
    Benchmark {
        executable: PathBuf,
        weights: PathBuf,
        #[arg(long, default_value = "qwen3-0.6b-q8")]
        model: String,
        #[arg(long, default_value_t = 4)]
        threads: u16,
        #[arg(long)]
        gpu: bool,
    },
    VmCheck {
        config: PathBuf,
    },
}

fn absolute(path: &Path) -> Result<PathBuf> {
    Ok(if path.is_absolute() {
        path.into()
    } else {
        std::env::current_dir()?.join(path)
    })
}
#[cfg(windows)]
fn private_home(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "absolute Kithrail home required");
    if !path.try_exists()? {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        kithrail_windows::create_dir(path)?;
    }
    checked_home(path)
}
#[cfg(unix)]
fn private_home(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "absolute Kithrail home required");
    if !path.try_exists()? {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)?;
    }
    checked_home(path)
}
fn checked_home(path: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    kithrail_windows::check_private(path, true)?;
    #[cfg(unix)]
    {
        let meta = fs::symlink_metadata(path)?;
        ensure!(
            meta.is_dir() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
            "Kithrail home must be a private, owner-only directory (0700)"
        );
    }
    Ok(path.canonicalize()?)
}

// A missing profile can indicate a planned move or removal. Stop cleanly
// before creating a directory, lock, device key, network endpoint or store.
fn service_home(path: &Path) -> Result<Option<PathBuf>> {
    ensure!(path.is_absolute(), "absolute Kithrail home required");
    if !path.try_exists()? {
        return Ok(None);
    }
    let dir = checked_home(path)?;
    #[cfg(unix)]
    ensure!(dir == path, "use the resolved service profile path");
    let meta = match dir.join("organization.sqlite").symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    ensure!(
        meta.is_file() && meta.len() >= 4096,
        "expected an existing encrypted Kithrail profile"
    );
    #[cfg(unix)]
    ensure!(
        meta.uid() == unsafe { libc::geteuid() } && meta.nlink() == 1 && meta.mode() & 0o022 == 0,
        "unexpected Kithrail database ownership, links or permissions"
    );
    Ok(Some(dir))
}
fn write_key(path: &Path, who: &Identity) -> Result<()> {
    kithrail_store::save_private(path, who.recovery().as_bytes())?;
    Ok(())
}
fn device(dir: &Path, key_file: Option<&Path>, create: bool) -> Result<Identity> {
    if let Some(path) = key_file {
        if !path.try_exists()? && create {
            write_key(path, &Identity::generate())?;
        }
        #[cfg(windows)]
        let key = kithrail_windows::read_private(path)?;
        #[cfg(unix)]
        let key = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        let md = key.metadata()?;
        #[cfg(windows)]
        ensure!(md.len() <= 128, "invalid recovery seed");
        #[cfg(unix)]
        ensure!(
            md.is_file()
                && md.mode() & 0o077 == 0
                && md.uid() == unsafe { libc::geteuid() }
                && md.len() <= 128,
            "expected a private recovery seed (0600)"
        );
        let mut seed = Zeroizing::new(String::new());
        key.take(129).read_to_string(&mut seed)?;
        Identity::from_recovery(&seed)
    } else {
        let label = recovery::label(dir);
        Identity::from_keyring(&label, create)
    }
}
fn lock(dir: &Path) -> Result<File> {
    #[cfg(windows)]
    let guard = kithrail_windows::open_lock(&dir.join("daemon.lock"))?;
    #[cfg(unix)]
    let guard = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join("daemon.lock"))?;
    guard
        .try_lock()
        .context("a daemon is already running in this installation")?;
    Ok(guard)
}
fn serving_lock(dir: &Path, existing_profile: bool) -> Result<Option<File>> {
    match lock(dir) {
        Err(error)
            if existing_profile
                && matches!(
                    error.downcast_ref::<std::fs::TryLockError>(),
                    Some(std::fs::TryLockError::WouldBlock)
                ) =>
        {
            Ok(None)
        }
        result => result.map(Some),
    }
}
fn print_json(data: &Value) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, data)?;
    writeln!(stdout)?;
    Ok(())
}
fn stdin(limit: usize) -> Result<Zeroizing<String>> {
    let mut value = Zeroizing::new(String::new());
    std::io::stdin()
        .lock()
        .take(limit as u64 + 1)
        .read_to_string(&mut value)?;
    ensure!(
        !value.trim().is_empty() && value.len() <= limit,
        "invalid stdin length"
    );
    Ok(value)
}
fn read_json(path: &Path) -> Result<Value> {
    if path == Path::new("-") {
        return Ok(serde_json::from_str(&stdin(kithrail_protocol::MAX_IPC)?)?);
    }
    ensure!(
        path.metadata()?.len() <= kithrail_protocol::MAX_IPC as u64,
        "configuration is too large"
    );
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

impl Args {
    fn check_service(&self) -> Result<()> {
        // Global options before the subcommand aren't visible while clap
        // validates local requires/conflicts. Inspect both spellings here,
        // before selecting a default profile or accessing credentials.
        if matches!(
            &self.command,
            Commands::Serve {
                existing_profile: true,
                ..
            }
        ) {
            ensure!(
                self.home.as_deref().is_some_and(Path::is_absolute) && self.key_file.is_none(),
                "a supervised node requires an absolute --home and the operating system keyring"
            );
        }
        Ok(())
    }
}

#[tokio::main(worker_threads = 4)]
async fn main() -> Result<()> {
    let args = Args::parse();
    args.check_service()?;
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "kithrail=info".into()),
        )
        .try_init()
        .ok();
    let dir = absolute(&args.home.unwrap_or_else(home))?;
    let key = args.key_file.as_deref();
    let request = match args.command {
        Commands::RetryReview {
            project,
            candidate,
            agent,
            expected,
        } => {
            json!({"op":"retry_review","project":project,"candidate":candidate,"agent":agent,"expected":expected})
        }
        Commands::VerifyHoldings { project } => json!({"op":"verify_holdings","project":project}),
        Commands::Outcome {
            project,
            objective,
            after,
        } => json!({"op":"outcome","project":project,"objective":objective,"after":after}),
        Commands::Recap {
            project,
            include_read,
            after,
            mark_seen,
        } => json!({
            "op":"recap","project":project,"include_read":include_read,"after":after,"mark_seen":mark_seen
        }),
        Commands::ChallengeFinding {
            project,
            record,
            reason,
        } => json!({"op":"challenge_finding","project":project,"record":record,"reason":reason}),
        Commands::ResolveFinding {
            project,
            record,
            challenge,
            uphold,
            reason,
        } => {
            json!({"op":"resolve_finding","project":project,"record":record,"challenge":challenge,"uphold":uphold,"reason":reason})
        }
        Commands::ReviewGroups {
            project,
            group,
            exclude,
            ordinary,
            confirm,
        } => {
            let groups = group
                .into_iter()
                .map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>())
                .collect::<Vec<_>>();
            let proposal = if ordinary {
                json!({"mode":"ordinary"})
            } else if groups.is_empty() {
                Value::Null
            } else {
                json!({"mode":"independent","groups":groups,"exclude":exclude})
            };
            json!({"op":"review_groups","project":project,"proposal":proposal,"confirm":confirm})
        }
        Commands::Volunteer { action } => match action {
            Volunteer::Offer {
                project,
                minutes,
                cores,
                review,
                confirm,
            } => {
                let request =
                    json!({"project":project,"minutes":minutes,"cores":cores,"review":review});
                match confirm {
                    Some(approval) => {
                        json!({"op":"offer_compute","request":request,"approval":approval})
                    }
                    None => json!({"op":"preview_compute","request":request}),
                }
            }
            Volunteer::Status => json!({"op":"offer_status"}),
            Volunteer::End => json!({"op":"end_offer"}),
        },
        Commands::Contribution { action } => return print_json(&action.execute(&dir)?),
        Commands::Supervise { action } => return print_json(&action.execute(&dir)?),
        Commands::CursorAuth { action } => action.request()?,
        Commands::Rewards { action } => return print_json(&action.execute(&dir)?),
        Commands::Fleet { action } => return print_json(&action.execute(&dir)?),
        Commands::Farm { action } => return print_json(&action.execute(&dir)?),
        Commands::PublicWork { action } => return print_json(&action.execute(&dir)?),
        Commands::Resources {
            expected,
            watts,
            daily_wh,
            no_power_limit,
            peer_mib_per_minute,
            no_transfer_limit,
        } => {
            let current = rpc(&dir, &json!({"op":"physical_limits"}))?;
            if watts.is_none()
                && !no_power_limit
                && peer_mib_per_minute.is_none()
                && !no_transfer_limit
            {
                return print_json(&current);
            }
            let mut limits: kithrail_store::PhysicalLimits =
                serde_json::from_value(current["limits"].clone())?;
            if let (Some(watts), Some(daily_wh)) = (watts, daily_wh) {
                limits.power = Some(kithrail_store::EnergyPlan { watts, daily_wh });
            } else if no_power_limit {
                limits.power = None;
            }
            if peer_mib_per_minute.is_some() || no_transfer_limit {
                limits.peer_mib_per_minute = peer_mib_per_minute;
            }
            json!({"op":"physical_limits","expected":expected.context("inspect resources and include --expected")?,"limits":limits})
        }
        Commands::Agent {
            project,
            agent,
            action,
            expected,
        } => {
            json!({"op":"agent","project":project,"agent":agent,"action":action,"expected":expected})
        }
        Commands::Machine {
            confirm: Some(expected),
            ..
        } => json!({"op":"confirm_machine","expected":expected}),
        Commands::Machine {
            track_volume: Some(enabled),
            expected,
            ..
        } => json!({"op":"track_volume","enabled":enabled,"expected":expected}),
        Commands::Machine { .. } => json!({"op":"machine"}),
        Commands::ExportWorker { output } => {
            return print_json(&kithrail_runtime::export_worker(&absolute(&output)?)?);
        }
        Commands::Relocate { confirm } => json!({"op":"relocate","expected":confirm}),
        Commands::CheckGuest => json!({"op":"check_guest"}),
        Commands::CheckGraphics { blender } => json!({"op":"check_graphics","blender":blender}),
        Commands::CheckRelease => return print_json(&kithrail_runtime::check_release().await?),
        Commands::Doctor { verify } => {
            return print_json(
                &kithrail_runtime::inspect_installation(
                    &dir,
                    None,
                    &kithrail_runtime::Settings::default().guest_defaults,
                    verify,
                )
                .await?,
            );
        }
        Commands::Init => {
            let dir = private_home(&dir)?;
            let _lock = lock(&dir)?;
            let path = dir.join("organization.sqlite");
            let who = device(&dir, key, !path.exists())?;
            let store = Store::open(&path, who)?;
            return print_json(&json!(store.identity().device()));
        }
        Commands::Serve {
            port,
            relay,
            offline,
            loopback,
            resume_network,
            existing_profile,
            handoff,
        } => {
            use desktop_network::Mode;
            let dir = if existing_profile {
                let Some(existing) = service_home(&dir)? else {
                    tracing::warn!("Existing profile missing. Service stopped.");
                    return Ok(());
                };
                existing
            } else {
                private_home(&dir)?
            };
            let path = dir.join("organization.sqlite");
            let ready = if let Some(expected) = handoff {
                ensure!(
                    path.symlink_metadata()?.is_file() && kithrail_core::valid_hash(&expected),
                    "expected an existing device"
                );
                let who = device(&dir, key, false)?;
                ensure!(who.id() == expected, "the stored device identity changed");
                std::io::stdout().write_all(b"ready\n")?;
                std::io::stdout().flush()?;
                let mut go = [0; 3];
                std::io::stdin().read_exact(&mut go)?;
                ensure!(&go == b"go\n", "dashboard cancelled the handoff");
                Some(who)
            } else {
                None
            };
            let Some(_lock) = serving_lock(&dir, existing_profile)? else {
                tracing::warn!("Another daemon owns this profile. Service stopped.");
                return Ok(());
            };
            let fresh = !existing_profile && !path.try_exists()?;
            let who = match ready {
                Some(who) => {
                    ensure!(path.symlink_metadata()?.is_file(), "missing profile");
                    who
                }
                None => device(&dir, key, fresh)?,
            };
            let db = if existing_profile {
                Store::open_existing(&path, who)?
            } else {
                Store::open(path, who)?
            };
            let mode = if resume_network {
                Mode::resume(&db, fresh)?
            } else {
                Mode::explicit(offline, loopback, port, relay.is_some())
            };
            // Persist a narrower choice even if a custom bind subsequently fails.
            if mode != Mode::Direct {
                db.set_local(desktop_network::KEY, &mode)?;
            }
            let inventory = Runtime::prepare_machine(&db)?;
            let peer = if mode == Mode::Offline || inventory.review_required() {
                None
            } else if loopback {
                Some(Peer::loopback(db.clone(), port).await?)
            } else {
                Some(
                    Peer::bind(
                        db.clone(),
                        port,
                        relay.as_deref().map(str::parse).transpose()?,
                    )
                    .await?,
                )
            };
            if mode == Mode::Direct && peer.is_some() {
                db.set_local(desktop_network::KEY, &mode)?;
            }
            let rt = Runtime::new_prepared(db, dir, peer, inventory)?;
            if rt.fleet_direct() {
                tokio::spawn(fleet::run(rt.clone()));
            }
            let stop = rt.stop.clone();
            #[cfg(unix)]
            let mut terminate =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
            tokio::spawn(async move {
                #[cfg(unix)]
                tokio::select! {_ = tokio::signal::ctrl_c()=>{},_=terminate.recv()=>{}}
                #[cfg(windows)]
                if tokio::signal::ctrl_c().await.is_err() {
                    return;
                }

                stop.cancel();
            });
            return rt.serve().await;
        }
        Commands::Request { json: input } => {
            if let Some(s) = input.filter(|s| s != "-") {
                serde_json::from_str(&s)?
            } else {
                serde_json::from_str(&stdin(kithrail_protocol::MAX_IPC)?)?
            }
        }
        Commands::Status { project, focus } => {
            json!({"op":"status","project":project,"focus":focus})
        }
        Commands::Account { action } => action.request()?,
        Commands::Invite(options) => options.request()?,
        Commands::Join(options) => options.request()?,
        Commands::Scope { project } => return print_json(&enrollment::scope(&dir, &project)?),
        Commands::FitGuest { project, expected } => {
            return print_json(&enrollment::guest::fit(
                &dir,
                &project,
                expected.as_deref(),
            )?);
        }
        Commands::Enroll(options) => options.request(&dir)?,
        Commands::PreviewShare {
            project,
            expected,
            query,
            offset,
        } => {
            json!({"op":"preview_share","project":project,"query":query,"offset":offset,"expected":expected})
        }
        Commands::Share { project, expected } => {
            json!({"op":"share","project":project,"expected":expected})
        }
        Commands::Revoke { project, device } => {
            json!({"op":"revoke","project":project,"device":device})
        }
        Commands::Settings => json!({"op":"settings"}),
        Commands::Concurrency(options) => return print_json(&options.run(&dir)?),
        Commands::Publisher { action } => match action {
            PublisherAction::Show { project } => json!({"op":"publisher","project":project}),
            PublisherAction::Mode {
                project,
                state,
                enabled,
            } => json!({
                "op":"publication_mode","project":project,"state":state,"enabled":enabled}),
            PublisherAction::Designate {
                project,
                node,
                state,
                allow_github,
                previous_access_removed,
            } => json!({
                "op":"authority","project":project,"publisher":node,"state":state,
                "enabled":allow_github,"previous_access_removed":previous_access_removed}),
            PublisherAction::Discover {
                project,
                state,
                app_id,
                installation_id,
                expires,
            } => json!({
                "op":"discover_publisher","project":project,"state":state,
                "app":{"app_id":app_id,"installation_id":installation_id,"expires":expires}
            }),
            PublisherAction::Inspect { enrollment } => {
                json!({"op":"inspect_publisher","enrollment":read_json(&enrollment)?})
            }
            PublisherAction::Enable {
                enrollment,
                approval,
            } => {
                json!({"op":"inspect_publisher","enrollment":read_json(&enrollment)?,"approval":approval})
            }
            PublisherAction::Withdraw { project } => {
                json!({"op":"withdraw_publisher","project":project})
            }
        },
        Commands::Identity => json!({"op":"identity"}),
        Commands::Dependencies { action } => match action {
            CargoAction::Inspect { project, locks } => {
                json!({"op":"inspect_cargo","project":project,"locks":locks})
            }
            CargoAction::Prepare {
                project,
                id,
                locks,
                quota_mib,
            } => {
                json!({"op":"prepare_cargo","project":project,"id":id,"locks":locks,"quota_mib":quota_mib})
            }
            CargoAction::Remove { project, id } => {
                json!({"op":"remove_cargo","project":project,"id":id})
            }
        },
        Commands::CancelInstall { id } => json!({"op":"cancel_install","id":id}),
        Commands::Baseline { project } => json!({"op":"baseline","project":project}),
        Commands::Detach { project, binding } => {
            json!({"op":"detach","project":project,"binding":binding})
        }
        Commands::Configure { file } => json!({"op":"configure","settings":read_json(&file)?}),
        Commands::Symbols { project, query } => {
            json!({"op":"symbols","project":project,"query":query})
        }
        Commands::Example { provider } if provider.is_empty() => json!({"op":"create_example"}),
        Commands::Example { provider } => json!({"op":"create_team_example","providers":provider}),
        Commands::FinishExample {
            project,
            candidate,
            output,
        } => {
            json!({"op":"finish_example","project":project,"candidate":candidate,"output":absolute(&output)?})
        }
        Commands::ConnectProject(options) => options.request()?,
        Commands::Create { spec, name, vision } => {
            let project = match (name, spec) {
                (None, Some(f)) => serde_json::from_value(read_json(&f)?)?,
                (Some(n), None) => ProjectSpec::observe(&n, &vision),
                _ => bail!("supply --name or --spec"),
            };
            project.check()?;
            json!({"op":"create","spec":project})
        }
        Commands::Objective(options) => options.request(&dir)?,
        Commands::Intake { action } => action.request(),
        Commands::Maintenance { action } => action.request(),
        Commands::Ticket { project } => json!({"op":"ticket","project":project}),
        Commands::Pair { ticket } => json!({"op":"pair","ticket":ticket}),
        Commands::Stop => json!({"op":"stop_local"}),
        Commands::Shutdown => json!({"op":"shutdown"}),
        Commands::Patch {
            project,
            candidate,
            repo,
            output,
        } => {
            json!({"op":"save_patch","project":project,"candidate":candidate,"repo":repo,"output":absolute(&output)?})
        }
        Commands::Adoption {
            project,
            candidate,
            approval,
        } => {
            return print_json(&adoption::run(
                &project,
                &candidate,
                approval.as_deref(),
                |request| rpc(&dir, request),
            )?);
        }
        Commands::Document {
            project,
            candidate,
            output,
        } => {
            json!({"op":"save_document","project":project,"candidate":candidate,"output":absolute(&output)?})
        }
        Commands::Export {
            project,
            object,
            output,
        } => json!({"op":"export","project":project,"object":object,"output":absolute(&output)?}),
        Commands::Backup { output } => json!({"op":"backup","path":absolute(&output)?}),
        Commands::Recovery { output } => {
            let dir = private_home(&dir)?;
            let who = device(&dir, key, false)?;
            write_key(&output, &who)?;
            return print_json(&json!({"device":who.id(),"path":output}));
        }
        Commands::Restore {
            backup,
            recovery_key,
        } => {
            let dir = private_home(&dir)?;
            let _lock = lock(&dir)?;
            let who = device(&dir, recovery_key.as_deref().or(key), false)?;
            return print_json(&recovery::check(
                &dir,
                &backup,
                who,
                true,
                recovery_key.is_some(),
            )?);
        }
        Commands::VerifyBackup { backup } => {
            let dir = private_home(&dir)?;
            let who = device(&dir, key, false)?;
            return print_json(&recovery::check(&dir, &backup, who, false, false)?);
        }
        Commands::Credential {
            alias,
            delete,
            create_only,
        } => {
            ensure!(
                matches!(alias.split('/').collect::<Vec<_>>().as_slice(),["provider","claude"|"cursor",account] if valid_name(account) && (delete || !matches!(*account,"claude-included"|"codex-included")))
                    || matches!(alias.split('/').collect::<Vec<_>>().as_slice(),["github",app,installation] if app.parse::<u64>().is_ok() && installation.parse::<u64>().is_ok()),
                "invalid local credential alias"
            );
            if delete {
                vault_delete(&alias)?;
            } else {
                let value = stdin(65536)?;
                if alias.starts_with("provider/") {
                    ensure!(!value.trim().contains(['\r', '\n']), "expected an API key");
                }
                if create_only {
                    if alias.starts_with("github/") {
                        kithrail_publisher::validate_app_key(value.trim().as_bytes())?;
                    }
                    kithrail_identity::vault_create(&alias, value.trim())?;
                } else {
                    vault_set(&alias, value.trim())?;
                }
            }
            return print_json(&json!({"updated":true}));
        }
        Commands::CodexStatus {
            executable,
            login_home,
        } => {
            return print_json(&json!(
                kithrail_providers::codex_status(&executable, &login_home).await?
            ));
        }
        Commands::ClaudeCode { action } => {
            use kithrail_claude_code::{Action, Auth};
            let action = match action {
                ClaudeCodeAction::Status => Action::Status,
                ClaudeCodeAction::Login => Action::Login,
                ClaudeCodeAction::Logout => Action::Logout,
            };
            let auth = Auth::default();
            let dir = private_home(&dir)?;
            let status = tokio::select! {
                result = auth.run(&dir, action) => result?,
                _ = tokio::signal::ctrl_c() => bail!("Claude Code authentication cancelled"),
            };
            return print_json(&json!(status));
        }
        Commands::Introduce {
            project,
            provider,
            model,
            expected,
            confirm_included,
            rename_pending,
        } => {
            ensure!(
                confirm_included == expected.is_some(),
                "review the selected models and confirm included usage only"
            );
            let dir = private_home(&dir)?;
            let result = tokio::select! {
                result=kithrail_runtime::introduce(&dir,&project,&provider,model.as_deref(),expected.as_deref(),rename_pending) => result?,
                _=tokio::signal::ctrl_c()=>bail!("Interrupted. Check saved profiles before retrying."),
            };
            return print_json(&result);
        }
        Commands::Focus { action } => action.request(&dir)?,
        Commands::Licenses { action } => action.request()?,
        Commands::ModelTrials { action } => action.request(),
        Commands::Ollama { action } => {
            let local = matches!(action, OllamaAction::Imported);
            let request = action.request(&dir)?;
            if local {
                return print_json(&request);
            }
            request
        }
        Commands::Catalog => return print_json(&json!(catalog()?)),
        Commands::Provision {
            model,
            quota_mib,
            from_file,
        } => {
            let dir = private_home(&dir)?;
            let chosen = catalog()?
                .into_iter()
                .find(|m| m.name == model)
                .context("unknown catalog model")?;
            require_local_license(&dir, key, &chosen)?;
            let cache = dir.join("models");
            let quota = u64::from(quota_mib) * 1048576;
            let cancel = CancellationToken::new();
            let dest = match from_file {
                Some(file) => {
                    chosen
                        .provision_file(&absolute(&file)?, &cache, quota, &cancel)
                        .await?
                }
                None => chosen.provision(&cache, quota, &cancel).await?,
            };
            return print_json(&json!({"model":model,"weights":dest,"license":chosen.license}));
        }
        Commands::Benchmark {
            executable,
            weights,
            model,
            threads,
            gpu,
        } => {
            let config = WorkerConfig {
                imported: None,
                executable: absolute(&executable)?,
                weights: absolute(&weights)?,
                threads,
                gpu,
                model,
            };
            require_local_license(&dir, key, &config.model_spec()?)?;
            let token = CancellationToken::new();
            let mut worker = Worker::launch(&config, &token).await?;
            let result = worker.benchmark(&token).await?;
            worker.stop().await;
            return print_json(&json!(result));
        }
        Commands::VmCheck { config } => {
            let cfg = serde_json::from_value(read_json(&config)?)?;
            let mut guest =
                kithrail_isolation::Session::boot(&cfg, CancellationToken::new()).await?;
            guest.seed("probe/file", b"private guest", false).await?;
            ensure!(
                guest.read("probe/file", 32).await? == b"private guest",
                "private disk mismatch"
            );
            guest.finish().await?;
            return print_json(&json!({"verified":true,"architecture":std::env::consts::ARCH}));
        }
    };
    let reply = tokio::task::spawn_blocking(move || rpc(&dir, &request)).await??;
    print_json(&reply)
}

#[cfg(test)]
mod service_tests {
    use super::*;

    #[test]
    fn service_requires_an_explicit_peer_choice_and_rejects_conflicting_resources() {
        let root = std::env::temp_dir().join("service-check");
        let path = root.to_str().unwrap();
        let base = ["kithraild", "--home", path, "serve", "--existing-profile"];
        let parse = |extra: &[&str]| -> Result<()> {
            Args::try_parse_from(base.into_iter().chain(extra.iter().copied()))?.check_service()
        };
        assert!(parse(&[]).is_err());
        assert!(parse(&["--offline"]).is_ok());
        assert!(parse(&["--resume-network"]).is_ok());
        for other in [
            "--resume-network",
            "--key-file=other",
            "--loopback",
            "--relay=https://example.org",
            "--port=45220",
            "--handoff=another",
        ] {
            assert!(parse(&["--offline", other]).is_err(), "{other}");
        }
        let service = ["serve", "--existing-profile", "--offline"];
        let checked =
            |args: Vec<&str>| -> Result<()> { Args::try_parse_from(args)?.check_service() };
        assert!(checked([&["kithraild"][..], &service, &["--home", path]].concat()).is_ok());
        assert!(
            checked(
                [
                    &["kithraild", "--home", path, "--key-file", "other"][..],
                    &service
                ]
                .concat()
            )
            .is_err()
        );
        assert!(checked([&["kithraild", "--home", "relative"][..], &service].concat()).is_err());
        assert!(checked(vec!["kithraild", "serve"]).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn service_will_not_create_or_replace_a_profile_or_compete_with_a_live_node() -> Result<()> {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let temp = tempfile::tempdir()?;
        let dir = temp.path().canonicalize()?.join("profile");
        assert_eq!(service_home(&dir)?, None);
        assert!(!dir.exists());
        private_home(&dir)?;
        assert_eq!(service_home(&dir)?, None);
        assert_eq!(fs::read_dir(&dir)?.count(), 0);
        let path = dir.join("organization.sqlite");
        fs::write(&path, [])?;
        assert!(service_home(&dir).is_err());
        fs::remove_file(&path)?;
        let real = dir.join("other");
        fs::write(&real, [0; 4096])?;
        symlink(&real, &path)?;
        assert!(service_home(&dir).is_err());
        fs::remove_file(&path)?;
        fs::hard_link(&real, &path)?;
        assert!(service_home(&dir).is_err());
        fs::remove_file(&real)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        assert_eq!(service_home(&dir)?.as_ref(), Some(&dir));
        let held = lock(&dir)?;
        assert!(serving_lock(&dir, true)?.is_none());
        assert!(serving_lock(&dir, false).is_err());
        drop(held);
        assert!(serving_lock(&dir, true)?.is_some());
        Ok(())
    }
}
