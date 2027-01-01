//! Personal, owner-initiated introductions before granting a worker any roles.
//! The foreground client uses the standard CLI login and the paired public
//! device key. Only the daemon can open a receipt and sign a project profile.
//! No model invocation, retries, account grants or role changes on import.
use super::*;
use kithrail_protocol::rpc;
use kithrail_providers::{Adapter, Binding, CLAUDE_PERSONAL, Payment, Stream};
#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::{collections::BTreeSet, fs, io::Read, path::Path, sync::atomic::AtomicBool};
use tokio::time::timeout;

const DOMAIN: &str = "kithrail/personal-introduction/v1";
const INBOX: &str = "introductions";
const MAX_RECEIPT: u64 = 16 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    project: Id,
    spec: Id,
    epoch: u64,
    provider: String,
    model: String,
    context: u32,
    // Only the validated character, never the conversation or CLI metadata.
    profile: Profile,
    input: u64,
    output: u64,
    millis: u64,
}

/// A single name-only follow-up for a pending profile. The original sealed
/// receipt remains immutable, and the follow-up has no appearance fields.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NameReceipt {
    project: Id,
    spec: Id,
    epoch: u64,
    choice: prompts::FullName,
    input: u64,
    output: u64,
    millis: u64,
}

fn read_receipt(path: &Path) -> Result<String> {
    private(path, false)?;
    let mut encrypted = String::new();
    #[cfg(windows)]
    let file = kithrail_windows::read_private(path)?;
    #[cfg(unix)]
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    file.take(MAX_RECEIPT + 1).read_to_string(&mut encrypted)?;
    ensure!(
        encrypted.len() <= MAX_RECEIPT as usize,
        "oversized profile receipt"
    );
    Ok(encrypted)
}

fn store_name(
    dir: &Path,
    device: &Device,
    id: &str,
    previous: &str,
    receipt: &NameReceipt,
) -> Result<()> {
    receipt.choice.display()?;
    ensure!(
        digest(&read_receipt(&dir.join(id))?) == previous,
        "original portrait changed"
    );
    let sealed = kithrail_identity::seal(
        device,
        &format!("{DOMAIN}/name/{id}/{previous}"),
        &serde_json::to_vec(receipt)?,
    )?;
    ensure!(
        sealed.len() <= MAX_RECEIPT as usize,
        "oversized name receipt"
    );
    kithrail_store::save_private(&dir.join(format!("{id}.name")), sealed.as_bytes())?;
    Ok(())
}

fn account(provider: &str) -> Result<&'static str> {
    match provider {
        "codex" => Ok("codex-included"),
        "claude" => Ok(CLAUDE_PERSONAL),
        _ => bail!("choose a personal provider"),
    }
}

#[cfg(windows)]
fn private(path: &Path, directory: bool) -> Result<()> {
    Ok(kithrail_windows::check_private(path, directory)?)
}
#[cfg(unix)]
fn private(path: &Path, directory: bool) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.uid() == unsafe { libc::geteuid() }
            && meta.mode() & 0o077 == 0
            && if directory {
                meta.is_dir()
            } else {
                meta.is_file() && meta.nlink() == 1 && meta.len() <= MAX_RECEIPT
            },
        "expected a private introduction directory or receipt"
    );
    Ok(())
}

fn inbox(home: &Path) -> Result<PathBuf> {
    let dir = home.join(INBOX);
    if !dir.try_exists()? {
        #[cfg(windows)]
        kithrail_windows::create_dir(&dir)?;
        #[cfg(unix)]
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    private(&dir, true)?;
    Ok(dir)
}

// A queued introduction or uncertain dispatch must never cause another
// automatic invocation if the owner assigns a role before import finishes.
pub(super) fn pending(home: &Path, agent: &str) -> bool {
    let path = home.join(INBOX).join(agent);
    [
        path.with_extension("hold"),
        path.with_extension("name.hold"),
        path.with_extension("name"),
        path,
    ]
    .iter()
    .any(|p| p.try_exists().unwrap_or(true))
}

fn store(dir: &Path, device: &Device, receipt: &Receipt) -> Result<()> {
    let id = Agent::identity(&device.id, &receipt.provider, &receipt.model);
    let encrypted = kithrail_identity::seal(
        device,
        &format!("{DOMAIN}/{id}"),
        &serde_json::to_vec(receipt)?,
    )?;
    ensure!(encrypted.len() <= MAX_RECEIPT as usize, "oversized receipt");
    kithrail_store::save_private(&dir.join(id), encrypted.as_bytes())?;
    Ok(())
}

fn introduction_slot(contribution: &Value, provider: &str) -> Result<()> {
    // Older nodes had no per-provider limits. If limits are present they
    // must decode, and zero stops even an explicitly approved batch.
    if let Some(value) = contribution.get("provider_slots") {
        let slots: kithrail_inference::ProviderSlots = serde_json::from_value(value.clone())?;
        ensure!(!slots.paused(provider), "{}", workflow::PROVIDER_PAUSED);
    }
    Ok(())
}

// A private filesystem lock serializes the interactive command even when
// the dashboard is closed. Background execution must remain paused.
fn paused(
    home: &Path,
    project: &str,
    provider: &str,
    generating: bool,
) -> Result<(Device, Id, u64, BTreeSet<Id>)> {
    let s = rpc(home, &json!({"op":"status","project":project}))?;
    if generating {
        introduction_slot(&s["contribution"], provider)?;
    }
    let node: Device = serde_json::from_value(s["device"].clone())?;
    ensure!(
        s["view"]["project"] == project
            && s["enrolled"] == true
            && s["policy"]["owner"] == node.id
            && s["policy"]["grants"]
                .as_object()
                .is_some_and(|m| m.len() == 1 && m.contains_key(&node.id))
            && s["view"]["spec"]["allowed_providers"]
                .as_array()
                .is_some_and(|v| v.iter().any(|item| item == provider)),
        "select a personal project that permits this provider"
    );
    ensure!(
        s["contribution"]["enabled"] == false
            && s["installation"].is_null()
            && (s["jobs"].as_array().is_some_and(Vec::is_empty)
                || s["jobs"].as_object().is_some_and(|m| m.is_empty()))
            && s["view"]["paused"] == false,
        "pause this node and finish setup before introductions"
    );
    let alias = account(provider)?;
    let billing = rpc(home, &json!({"op":"account","account":alias}))?;
    ensure!(
        billing["allowance"]["outstanding"]
            .as_object()
            .is_some_and(|m| m.is_empty())
            && billing["allowance"]["cap_micros"] == 0
            && billing["allowance"]["capacity"] == 0
            && billing["authorization"].is_null()
            && billing["models"].as_array().is_some_and(Vec::is_empty),
        "an account grant, assignment or unresolved call already exists. Use the regular workforce flow"
    );
    let known = s["view"]["agents"]
        .as_object()
        .context("missing project roster")?
        .keys()
        .cloned()
        .collect();
    Ok((
        node,
        s["spec_hash"]
            .as_str()
            .context("missing local scope")?
            .to_owned(),
        s["policy"]["epoch"].as_u64().context("missing policy")?,
        known,
    ))
}

// This foreground batch has no worker grant and cannot write the ledger.
// Even if a valid answer arrived before a warning, don't start another
// affected introduction against the same approval.
#[derive(Default)]
struct BatchLimits(Mutex<BTreeSet<kithrail_providers::LimitScope>>);

impl BatchLimits {
    fn observe(&self, signal: kithrail_providers::RateSignal, at: u64) {
        if !kithrail_providers::WindowPolicy::default().allows_claude(signal, at) {
            self.0.lock().insert(signal.scope);
        }
    }

    fn blocks(&self, model: &str) -> bool {
        self.0.lock().iter().any(|scope| scope.applies_to(model))
    }
}

pub async fn introduce(
    home: &Path,
    project: &str,
    provider: &str,
    model: Option<&str>,
    expected: Option<&str>,
    rename_pending: bool,
) -> Result<Value> {
    ensure!(valid_name(project), "invalid project");
    let alias = account(provider)?;
    let dir = inbox(home)?;
    #[cfg(windows)]
    let lock = kithrail_windows::open_lock(&dir.join("lock"))?;
    #[cfg(unix)]
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("lock"))?;
    lock.try_lock()
        .context("another introduction is in progress")?;
    let (node, spec, epoch, mut known) = paused(home, project, provider, expected.is_some())?;
    let endpoint = if provider == "claude" {
        Endpoint::ClaudeCode {
            home: home.to_owned(),
        }
    } else {
        let login = home.join("codex-login");
        private(&login, true)?;
        Endpoint::Codex {
            home: login,
            executable: providers::codex_binary()?,
        }
    };
    // Current nodes also know cached profiles from other projects. Use the
    // local eligibility list without fetching any other project's content.
    // An older running node can still stage the first project during upgrade.
    let state = rpc(home, &json!({"op":"status","project":project}))?;
    let mut reenroll = BTreeSet::<String>::new();
    let catalog: kithrail_providers::Catalog = if state["personal_providers"]
        .as_array()
        .is_some_and(|providers| providers.iter().any(|kind| kind == provider))
    {
        let response = rpc(
            home,
            &json!({"op":"provider_models","source":{"provider":provider,"account":alias}}),
        )?;
        let list: kithrail_providers::Catalog =
            serde_json::from_value(response["catalog"].clone())?;
        ensure!(list.provider == provider, "unexpected provider catalog");
        let eligible: BTreeSet<String> =
            serde_json::from_value(response["offer"]["eligible"].clone())?;
        let missing: BTreeSet<String> = serde_json::from_value(response["introductions"].clone())?;
        if let Some(models) = response.get("requires_enrollment") {
            reenroll = serde_json::from_value(models.clone())?;
        }
        for m in &list.models {
            if !eligible.contains(&m.id) || !missing.contains(&m.id) {
                known.insert(Agent::identity(&node.id, provider, &m.id));
            }
        }
        list
    } else {
        ensure!(
            state["projects"].as_array().is_some_and(|p| p.len() == 1),
            "update this node before multi-project introductions"
        );
        endpoint.discover(alias).await?
    };
    ensure!(
        catalog.limits.as_ref().is_none_or(|s| s.authenticated),
        "sign in to Codex first"
    );
    let mut pending = Vec::new();
    let mut selected = Vec::new();
    let mut existing = Vec::new();
    let mut names = Vec::new();
    let mut unresolved = Vec::new();
    let mut previous = Map::new();
    ensure!(
        model.is_none_or(|m| catalog.models.iter().any(|v| v.id == m)),
        "model missing from the included catalog"
    );
    for m in catalog.models {
        if model.is_some_and(|id| id != m.id) {
            continue;
        }
        if reenroll.contains(&m.id) {
            ensure!(
                model.is_none(),
                "this model needs a new identity. Use provider setup for a fresh enrollment"
            );
            continue;
        }
        let id = Agent::identity(&node.id, provider, &m.id);
        let original = dir.join(&id);
        if known.contains(&id) {
            existing.push(m.id);
        } else if original.with_extension("name").try_exists()? {
            names.push(m.id);
        } else if original.with_extension("name.hold").try_exists()?
            || original.with_extension("hold").try_exists()?
        {
            unresolved.push(m.id);
        } else if original.try_exists()? && rename_pending {
            previous.insert(id, digest(&read_receipt(&original)?));
            selected.push(m);
        } else if original.try_exists()? {
            pending.push(m.id);
        } else if !rename_pending {
            selected.push(m);
        }
    }
    ensure!(selected.len() <= 32, "select a smaller batch");
    let approval = digest(&(
        DOMAIN,
        &node,
        project,
        &spec,
        epoch,
        provider,
        &selected,
        rename_pending,
        &previous,
    ));
    let Some(expected) = expected else {
        return Ok(
            json!({"provider":provider,"expected":approval,"calls":selected.len(),"models":selected,
            "registered":existing,"pending_import":pending,"pending_full_names":names,"unresolved":unresolved,
            "requires_enrollment":reenroll,
            "rename_pending":rename_pending,"spending_micros":0,"project_work":false}),
        );
    };
    ensure!(
        expected == approval,
        "scope or model list changed. Preview the introductions again"
    );
    let mut results = Vec::new();
    let expires = now() + 900;
    let limits = Arc::new(BatchLimits::default());
    let mut deferred = Vec::new();
    for m in selected {
        if limits.blocks(&m.id) {
            deferred.push(m.id);
            continue;
        }
        let (current, current_spec, current_epoch, registered) =
            paused(home, project, provider, true)?;
        let id = Agent::identity(&node.id, provider, &m.id);
        ensure!(
            node == current
                && spec == current_spec
                && epoch == current_epoch
                && !registered.contains(&id)
                && now() < expires,
            "introduction approval changed or expired"
        );
        let prompt = if rename_pending {
            ensure!(
                previous.get(&id) == Some(&digest(&read_receipt(&dir.join(&id))?)),
                "pending portrait changed"
            );
            prompts::name_prompt(provider, &m.id, &node.id)
        } else {
            prompts::connection_prompt(provider, &m.id, &node.id)
        };
        let sent = Arc::new(AtomicBool::new(false));
        let marker = sent.clone();
        let current = limits.clone();
        let stream: Stream = Arc::new(move |update| match update {
            Update::Dispatched => marker.store(true, Ordering::Release),
            Update::ClaudeWindow { signal } => current.observe(signal, now()),
            _ => {}
        });
        let hold = dir
            .join(&id)
            .with_extension(if rename_pending { "name.hold" } else { "hold" });
        kithrail_store::save_private(
            &hold,
            b"Included profile request. Verify before retrying." as &[u8],
        )
        .context("unresolved introduction. Verify provider usage before retrying")?;
        let answer = timeout(Duration::from_secs(120), async {
            match &endpoint {
                Endpoint::Codex { executable, home } => {
                    kithrail_providers::codex_introduction(
                        executable, home, &m.id, &prompt, &stream,
                    )
                    .await
                }
                Endpoint::ClaudeCode { .. } => {
                    let b = Binding {
                        generation: None,
                        id: id.clone(),
                        endpoint: endpoint.clone(),
                        model: m.id.clone(),
                        family: providers::family(provider, &m.id),
                        context: m.context,
                        skills: Default::default(),
                        projects: Default::default(),
                        disabled: false,
                        payment: Payment::Included {
                            account: alias.to_owned(),
                            overages_disabled: true,
                            expires,
                        },
                    };
                    Adapter::new(b)?
                        .generate(&prompt, &CancellationToken::new(), stream)
                        .await
                }
                _ => bail!("unsupported introduction"),
            }
        })
        .await
        .context("provider introduction timed out")
        .and_then(|r| r);
        if !sent.load(Ordering::Acquire) {
            fs::remove_file(&hold)?;
            answer?;
            bail!("provider did not confirm dispatch");
        }
        let answer = answer?;
        if rename_pending {
            let receipt = NameReceipt {
                project: project.to_owned(),
                spec: spec.clone(),
                epoch,
                choice: serde_json::from_str(&answer.text)?,
                input: answer.input,
                output: answer.output,
                millis: answer.millis,
            };
            store_name(&dir, &node, &id, &previous[&id], &receipt)?;
            fs::remove_file(&hold)?;
            results.push(
                json!({"model":m.id,"name":receipt.choice.display()?,"portrait_preserved":true,
                "input":receipt.input,"output":receipt.output}),
            );
            continue;
        }
        let profile = prompts::connection_profile(&answer.text)?;
        let receipt = Receipt {
            project: project.to_owned(),
            spec: spec.clone(),
            epoch,
            provider: provider.to_owned(),
            model: m.id,
            context: m.context,
            profile,
            input: answer.input,
            output: answer.output,
            millis: answer.millis,
        };
        store(&dir, &node, &receipt)?;
        fs::remove_file(&hold)?;
        results.push(json!({"model":receipt.model,"name":receipt.profile.name,"presentation":receipt.profile.presentation,
            "input":receipt.input,"output":receipt.output}));
    }
    let saved = rpc(home, &json!({"op":"import_introductions"})).ok();
    Ok(
        json!({"provider":provider,"created":results,"deferred_for_quota":deferred,"imported":saved,"spending_micros":0,"project_work":false}),
    )
}

impl Runtime {
    pub(super) fn import_introductions(&self) -> Result<usize> {
        let dir = self.home.join(INBOX);
        if !dir.try_exists()? {
            return Ok(0);
        }
        private(&dir, true)?;
        let mut count = 0;
        for row in fs::read_dir(&dir)?.take(1024) {
            let file = row?;
            let name = file.file_name();
            let Some(id) = name.to_str().filter(|s| valid_hash(s)) else {
                continue;
            };
            match self.import_profile(&file.path(), id) {
                Ok(()) => {
                    fs::remove_file(file.path())?;
                    let follow_up = file.path().with_extension("name");
                    if follow_up.try_exists()? {
                        fs::remove_file(follow_up)?;
                    }
                    count += 1;
                }
                Err(error) => tracing::warn!(%error,"Pending personal profile did not import"),
            }
        }
        Ok(count)
    }

    fn import_profile(&self, path: &Path, id: &str) -> Result<()> {
        ensure!(
            path.with_extension("name").try_exists()?
                || !path.with_extension("name.hold").try_exists()?,
            "pending name request"
        );
        let encrypted = read_receipt(path)?;
        let who = self.db.identity();
        let node = who.id();
        let mut r: Receipt =
            serde_json::from_slice(&who.open(&format!("{DOMAIN}/{id}"), &encrypted)?)?;
        let alias = account(&r.provider)?;
        let mut calls = 1;
        let mut unreported = u64::from(r.input == 0 && r.output == 0);
        let follow_up = path.with_extension("name");
        if follow_up.try_exists()? {
            let sealed = read_receipt(&follow_up)?;
            let context = format!("{DOMAIN}/name/{id}/{}", digest(&encrypted));
            let n: NameReceipt = serde_json::from_slice(&who.open(&context, &sealed)?)?;
            ensure!(
                n.project == r.project && n.spec == r.spec && n.epoch == r.epoch,
                "name belongs to a different project revision"
            );
            r.profile.name = n.choice.display()?;
            r.input = r
                .input
                .checked_add(n.input)
                .context("invalid input count")?;
            r.output = r
                .output
                .checked_add(n.output)
                .context("invalid output count")?;
            r.millis = r.millis.checked_add(n.millis).context("invalid duration")?;
            calls += 1;
            unreported += u64::from(n.input == 0 && n.output == 0);
        }
        let charter = self.db.charter(&r.project)?;
        let policy = charter.current();
        let v = self.access(&r.project)?;
        ensure!(
            policy.owner == node
                && policy.grants.len() == 1
                && policy.epoch == r.epoch
                && !v.paused
                && digest(&v.spec) == r.spec
                && v.spec.allowed_providers.contains(&r.provider)
                && self.assigned(&v)?.covers(&v)
                && r.model
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
                && matches!(
                    r.profile.presentation.as_str(),
                    "neutral" | "androgynous" | "masculine" | "feminine"
                )
                && prompts::full_name(&r.profile.name)
                && (1024..=2_000_000).contains(&r.context),
            "profile scope changed or receipt invalid"
        );
        let mut a = Agent {
            generation: None,
            node,
            provider: r.provider.clone(),
            model: r.model.clone(),
            family: providers::family(&r.provider, &r.model),
            capabilities: Default::default(),
            context: r.context,
            profile: r.profile,
            weight_license: None,
        };
        a.check()?;
        ensure!(a.id() == id, "profile for another device or connection");
        // Account withdrawal and profile import must not race each other.
        let state = self.state.lock();
        let mut registry = incarnation::Registry::load(&self.db)?;
        ensure!(
            registry
                .account_agent(who, &a.provider, &a.model, alias)
                .as_deref()
                == Some(id)
                && !v.retired_agents.contains_key(id),
            "the pending introduction belongs to a retired connection"
        );
        if v.agents.contains_key(id) {
            return Ok(());
        }
        registry.stage_personal(who, &self.machine.lock(), &a, alias)?;
        let stats = kithrail_store::ModelUsage {
            agent: id.into(),
            provider: r.provider,
            model: r.model,
            activity: "Connecting".into(),
            input: r.input,
            output: r.output,
            millis: r.millis,
            calls,
            unreported,
            ..Default::default()
        };
        self.db
            .record_introduction(&r.project, stats, alias, &a.profile, &json!(registry))?;
        a.profile = self
            .db
            .local(&workflow::profile_key(id))?
            .context("missing saved profile")?;
        ensure!(
            prompts::full_name(&a.profile.name),
            "saved profile needs a full name"
        );
        self.event(&r.project, Action::Profile { agent: a })?;
        drop(state);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[test]
    fn foreground_introductions_obey_the_selected_providers_current_limit() -> Result<()> {
        let settings = json!({"provider_slots":{"codex":0,"claude":1}});
        assert!(introduction_slot(&settings, "codex").is_err());
        introduction_slot(&settings, "claude")?;
        introduction_slot(&json!({}), "codex")?;
        assert!(introduction_slot(&json!({"provider_slots":null}), "claude").is_err());
        Ok(())
    }

    #[test]
    fn introductions_defer_only_affected_models_when_the_last_answer_reports_a_limit() {
        use kithrail_providers::{LimitScope, LimitState, RateSignal};
        let limits = BatchLimits::default();
        let signal = RateSignal {
            scope: LimitScope::SevenDaySonnet,
            state: LimitState::Warning,
            used: Some(82),
            resets_at: None,
        };
        limits.observe(signal, 10);
        assert!(limits.blocks("claude-sonnet-4-6"));
        assert!(!limits.blocks("claude-opus-4-6"));
        limits.observe(
            RateSignal {
                scope: LimitScope::FiveHour,
                used: None,
                ..signal
            },
            11,
        );
        assert!(limits.blocks("claude-opus-4-6"));
        assert!(limits.blocks("claude-haiku-4-5"));
    }

    fn fixture(home: &Path) -> Result<(Arc<Runtime>, Receipt)> {
        let db = Store::open(home.join("state.db"), Identity::generate())?;
        let mut spec = ProjectSpec::observe("Personal", "Organize a set of design notes");
        spec.allowed_providers
            .extend(["claude".into(), "codex".into()]);
        let project = db.create(spec.clone())?;
        let rt = Runtime::new(db, home.into(), None)?;
        rt.enable_assignment(&project, Map::new(), false)?;
        let epoch = rt.db.charter(&project)?.current().epoch;
        let profile = prompts::connection_profile(&prompts::sample_profile("Sample").to_string())?;
        Ok((
            rt,
            Receipt {
                project,
                spec: digest(&spec),
                epoch,
                provider: "claude".into(),
                model: "claude-sonnet-5-5".into(),
                context: 16_384,
                profile,
                input: 72,
                output: 49,
                millis: 1000,
            },
        ))
    }

    #[tokio::test]
    async fn restart_imports_once_without_assigning_or_enabling_work() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (rt, receipt) = fixture(tmp.path())?;
        let device = rt.db.identity().device();
        let id = Agent::identity(&device.id, &receipt.provider, &receipt.model);
        let dir = inbox(tmp.path())?;
        store(&dir, &device, &receipt)?;
        let bytes = fs::read_to_string(dir.join(&id))?;
        assert!(!bytes.contains(&receipt.model) && !bytes.contains(&receipt.profile.name));
        assert!(store(&dir, &device, &receipt).is_err());
        let db = rt.db.clone();
        drop(rt);
        let rt = Runtime::new(db.clone(), tmp.path().into(), None)?;
        assert!(!dir.join(&id).exists());
        let view = db.view(&receipt.project)?;
        assert_eq!(view.agents.len(), 1);
        assert_eq!(view.agents[&id].profile, receipt.profile);
        assert!(view.agents[&id].capabilities.is_empty());
        assert!(rt.settings().bindings.is_empty());
        assert!(!rt.settings().contribution.enabled);
        assert_eq!(
            db.allowance(CLAUDE_PERSONAL)?,
            kithrail_store::Allowance::default()
        );
        // Simulate a process exit between signing the profile and unlinking its receipt.
        kithrail_store::save_private(&dir.join(&id), bytes.as_bytes())?;
        assert_eq!(rt.import_introductions()?, 1);
        assert_eq!(rt.import_introductions()?, 0);
        let usage = db.account_usage(CLAUDE_PERSONAL)?.tokens;
        assert_eq!((usage.calls, usage.input, usage.output), (1, 72, 49));
        assert_eq!(db.generation_stats(&receipt.project)?[0].calls, 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_personal_profile_is_bound_before_its_first_assignment() -> Result<()> {
        for legacy in [false, true] {
            let tmp = tempfile::tempdir()?;
            let (rt, r) = fixture(tmp.path())?;
            let db = rt.db.clone();
            let owner = db.identity().device();
            let dir = inbox(tmp.path())?;
            let base = Agent::identity(&owner.id, &r.provider, &r.model);
            store(&dir, &owner, &r)?;
            assert_eq!(rt.import_introductions()?, 1);
            assert!(rt.settings().bindings.is_empty());
            if legacy {
                // Old profiles included encrypted usage but no generation slot.
                db.remove_local(incarnation::KEY)?;
            }
            drop(rt);
            let rt = Runtime::new(db.clone(), tmp.path().into(), None)?;
            let mut registry = incarnation::Registry::load(&db)?;
            assert!(
                registry
                    .account_agent(db.identity(), &r.provider, &r.model, "different-account")
                    .is_none()
            );
            let mut binding = crate::tests::local(&r.project, &["draft"]);
            binding.endpoint = Endpoint::ClaudeCode {
                home: tmp.path().join("unused"),
            };
            binding.family = providers::family(&r.provider, &r.model);
            binding.model = r.model.clone();
            binding.payment = Payment::Included {
                account: CLAUDE_PERSONAL.into(),
                overages_disabled: true,
                expires: now() + 60,
            };
            registry.install(db.identity(), &rt.machine.lock(), &mut binding)?;
            assert_eq!(workflow::identity(&owner.id, &binding), base);
            // The real runtime still has no binding or grant. Withdrawal
            // must retire this dormant profile and deny a replayed receipt.
            rt.withdraw_account(CLAUDE_PERSONAL)?;
            assert!(db.view(&r.project)?.retired_agents.contains_key(&base));
            store(&dir, &owner, &r)?;
            assert_eq!(rt.import_introductions()?, 0);
            let mut cleared = incarnation::Registry::load(&db)?;
            cleared.install(db.identity(), &rt.machine.lock(), &mut binding)?;
            let fresh = workflow::identity(&owner.id, &binding);
            assert_ne!(fresh, base);
            assert!(
                db.local::<Profile>(&workflow::profile_key(&fresh))?
                    .is_none()
            );
            assert_eq!(db.account_usage(CLAUDE_PERSONAL)?.tokens.calls, 1);
        }
        Ok(())
    }

    #[tokio::test]
    async fn unreadable_wallet_data_cannot_block_retirement_in_other_projects() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (rt, r) = fixture(tmp.path())?;
        let db = &rt.db;
        let device = db.identity().device();
        let id = Agent::identity(&device.id, &r.provider, &r.model);
        store(&inbox(tmp.path())?, &device, &r)?;
        assert_eq!(rt.import_introductions()?, 1);
        let view = db.view(&r.project)?;
        let other = db.create(view.spec.clone())?;
        rt.event(
            &other,
            Action::Profile {
                agent: view.agents[&id].clone(),
            },
        )?;
        db.set_local(
            "private-rewards/session/v1",
            &json!("unsupported test wallet format"),
        )?;
        rt.withdraw_account(CLAUDE_PERSONAL)?;
        for project in [r.project, other] {
            assert!(db.view(&project)?.retired_agents.contains_key(&id));
        }
        Ok(())
    }

    #[tokio::test]
    async fn full_name_is_bound_to_the_original_and_preserves_appearance_and_usage() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (rt, mut r) = fixture(tmp.path())?;
        let device = rt.db.identity().device();
        let dir = inbox(tmp.path())?;
        let id = Agent::identity(&device.id, &r.provider, &r.model);
        let path = dir.join(&id);
        r.profile.name = "Original".into();
        r.profile.avatar.hair = 3;
        store(&dir, &device, &r)?;
        // An old first-only receipt stays encrypted until its owner approves
        // another name request. Import itself must never make a paid call.
        assert_eq!(rt.import_introductions()?, 0);
        assert!(pending(tmp.path(), &id));
        assert!(rt.db.view(&r.project)?.agents.is_empty());
        assert_eq!(rt.db.account_usage(CLAUDE_PERSONAL)?.tokens.calls, 0);
        let original = read_receipt(&path)?;
        let new = NameReceipt {
            project: r.project.clone(),
            spec: r.spec.clone(),
            epoch: r.epoch,
            choice: prompts::FullName {
                first_name: "New".into(),
                last_name: "Identity".into(),
            },
            input: 14,
            output: 12,
            millis: 220,
        };
        assert!(store_name(&dir, &device, &id, &digest("wrong"), &new).is_err());
        kithrail_store::save_private(&path.with_extension("name.hold"), &b"pending"[..])?;
        assert_eq!(rt.import_introductions()?, 0);
        assert!(pending(tmp.path(), &id));
        store_name(&dir, &device, &id, &digest(&original), &new)?;
        assert_eq!(original, read_receipt(&path)?);
        assert!(!read_receipt(&path.with_extension("name"))?.contains("Identity"));
        assert!(store_name(&dir, &device, &id, &digest(&original), &new).is_err());
        // A crash after persisting the answer but before releasing its hold
        // can safely resume the import without a second model request.
        assert_eq!(rt.import_introductions()?, 1);
        fs::remove_file(path.with_extension("name.hold"))?;
        assert!(!path.exists() && !path.with_extension("name").exists());
        let received = rt.db.view(&r.project)?.agents[&id].clone();
        assert_eq!(received.profile.name, "New Identity");
        assert_eq!(received.profile.avatar, r.profile.avatar);
        assert_eq!(received.profile.presentation, r.profile.presentation);
        assert!(received.capabilities.is_empty());
        let totals = rt.db.account_usage(CLAUDE_PERSONAL)?.tokens;
        assert_eq!((totals.calls, totals.input, totals.output), (2, 86, 61));
        assert_eq!(rt.db.generation_stats(&r.project)?[0].calls, 2);
        assert!(!pending(tmp.path(), &id));
        let snapshot = rt.dashboard(Some(&r.project))?;
        assert_eq!(
            snapshot["account_usage"][CLAUDE_PERSONAL]["tokens"]["calls"],
            2
        );
        assert!(snapshot["accounts"].get(CLAUDE_PERSONAL).is_none());
        Ok(())
    }

    #[tokio::test]
    async fn mixed_roster_survives_database_reopen_with_separate_usage_and_no_grants() -> Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let (rt, mut r) = fixture(tmp.path())?;
        let who = rt.db.identity().clone();
        let device = who.device();
        let dir = inbox(tmp.path())?;
        let mut expected = Map::new();
        for i in 0..12u8 {
            r.provider = if i < 3 { "claude" } else { "codex" }.into();
            r.model = format!("fixture-{i}");
            r.profile.avatar.hair = i % 6;
            r.profile.avatar.eyes = i % 4;
            let agent = Agent::identity(&device.id, &r.provider, &r.model);
            store(&dir, &device, &r)?;
            let portrait = read_receipt(&dir.join(&agent))?;
            // A shared first name must never collapse distinct provider identities.
            let name = NameReceipt {
                project: r.project.clone(),
                spec: r.spec.clone(),
                epoch: r.epoch,
                choice: prompts::FullName {
                    first_name: "Sample".into(),
                    last_name: format!("Test{}", char::from(b'a' + i)),
                },
                input: 4,
                output: 6,
                millis: 90,
            };
            store_name(&dir, &device, &agent, &digest(&portrait), &name)?;
            let mut profile = r.profile.clone();
            profile.name = name.choice.display()?;
            expected.insert(agent, profile);
        }
        drop(rt);
        for _ in 0..2 {
            let db = Store::open(tmp.path().join("state.db"), who.clone())?;
            let rt = Runtime::new(db.clone(), tmp.path().into(), None)?;
            assert_eq!(rt.import_introductions()?, 0);
            let view = db.view(&r.project)?;
            assert_eq!(view.agents.len(), expected.len());
            for (id, profile) in &expected {
                assert_eq!(&view.agents[id].profile, profile);
                assert!(view.agents[id].capabilities.is_empty());
                assert!(!pending(tmp.path(), id));
            }
            let snapshot = rt.dashboard(Some(&r.project))?;
            assert_eq!(snapshot["contribution"]["enabled"], false);
            assert_eq!(snapshot["bindings"], json!([]));
            assert_eq!(snapshot["accounts"], json!({}));
            for (account, models) in [(CLAUDE_PERSONAL, 3), ("codex-included", 9)] {
                let usage = db.account_usage(account)?;
                assert_eq!(usage.models.len() as u64, models);
                assert_eq!(usage.tokens.input, models * 76);
                assert_eq!(usage.tokens.output, models * 55);
                assert_eq!(
                    snapshot["account_usage"][account]["tokens"]["calls"],
                    models * 2
                );
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn mismatched_scope_invalid_receipts_and_links_never_create_profiles() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let (rt, mut receipt) = fixture(tmp.path())?;
        let device = rt.db.identity().device();
        let id = Agent::identity(&device.id, &receipt.provider, &receipt.model);
        let dir = inbox(tmp.path())?;
        let path = dir.join(&id);
        receipt.epoch += 1;
        store(&dir, &device, &receipt)?;
        assert_eq!(rt.import_introductions()?, 0);
        assert!(path.is_file());
        fs::remove_file(&path)?;
        receipt.epoch -= 1;
        receipt.spec = digest(&"stale");
        store(&dir, &device, &receipt)?;
        assert!(rt.import_profile(&path, &id).is_err());
        fs::remove_file(&path)?;
        receipt.spec = digest(&rt.db.view(&receipt.project)?.spec);
        let other = Identity::generate().device();
        store(&dir, &other, &receipt)?;
        let foreign = dir.join(Agent::identity(
            &other.id,
            &receipt.provider,
            &receipt.model,
        ));
        assert!(rt.import_profile(&foreign, &id).is_err());
        #[cfg(unix)]
        std::os::unix::fs::symlink(&foreign, &path)?;
        #[cfg(windows)]
        fs::hard_link(&foreign, &path)?;
        assert_eq!(rt.import_introductions()?, 0);
        #[cfg(unix)]
        assert!(path.is_symlink());
        #[cfg(windows)]
        assert!(kithrail_windows::read_private(&path).is_err());
        assert!(foreign.is_file());
        assert!(rt.db.view(&receipt.project)?.agents.is_empty());
        assert_eq!(rt.db.account_usage(CLAUDE_PERSONAL)?.tokens.calls, 0);
        Ok(())
    }
}
