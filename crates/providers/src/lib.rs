//! Provider-side processes have no project checkout. Prompts contain only
//! context selected by the broker. Native tool requests are never executed.
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use kithrail_core::{Id, now, valid_name};
pub use kithrail_inference::{Completion, Prompt};
use kithrail_inference::{Worker, WorkerConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::Mutex,
    time::timeout,
};
use tokio_util::sync::CancellationToken;

mod claude;
mod schema;
mod threads;
/// Closed, independently checked patterns for local structured output.
pub const SINGLE_LINE: &str = r"^[^\n\r]+$";
pub const UNNUMBERED_PROSE: &str = "^[^}0-9][^0-9]*$";
pub const UNNUMBERED_SENTENCE: &str = "^[^}.0-9][^0-9]*$";
mod dispatch;
pub use dispatch::confirmed_unsent;
use dispatch::{Dispatch, send};
mod discovery;
pub use discovery::{AvailableModel, Catalog, CursorAccount};
pub use kithrail_claude_code::{LimitScope, LimitState, RateSignal};
mod codex;
mod cursor;
pub use codex::{
    CodexStatus, CodexWindow, codex_introduction, codex_login, codex_logout, codex_status,
    codex_status_checked,
};
pub use cursor::access::{CursorStatus, cursor_login, cursor_status, forget_cursor_login};
/// Run an owner-local comparison before starting the turn. Never serialize
/// the provider's login label into status events or the agent profile.
pub type LoginCheck = Arc<dyn Fn(Option<&str>) -> Result<()> + Send + Sync>;
/// This device's personal Claude Code session never reads an API credential.
pub const CLAUDE_PERSONAL: &str = "claude-included";

/// The SDK catalog also advertises credit-only models and dynamic routers.
/// This allowlist narrows an explicit included-usage grant. It cannot
/// establish entitlement or disable overages on the owner's behalf.
pub fn cursor_first_party(model: &str) -> bool {
    matches!(model, "grok-4.7" | "grok-4.6" | "grok-4.5" | "composer-2.5")
}

/// A completed turn did not conform to its schema. This is distinct from
/// cancellation, authorization, protocol, resource and billing failures.
#[derive(Debug)]
pub struct InvalidOutput;
impl std::fmt::Display for InvalidOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("model returned invalid structured output")
    }
}
impl std::error::Error for InvalidOutput {}

fn structured(text: &str, schema: Option<&Value>) -> Result<Value> {
    let data: Value = serde_json::from_str(text).context(InvalidOutput)?;
    if let Some(shape) = schema {
        schema::validate(shape, &data).context(InvalidOutput)?;
    }
    Ok(data)
}

/// The operator must establish the external financial boundary through the
/// provider. A client-side request/step limit is never a billing guarantee.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Payment {
    Free,
    Included {
        account: Id,
        overages_disabled: bool,
        expires: u64,
    },
    HardCap {
        account: Id,
        non_reloading: bool,
        ceiling_micros: u64,
        /// One fully reserved cap, never concurrent requests. Older grants
        /// must retain the original one-call settlement behavior.
        #[serde(default = "one_call", skip_serializing_if = "is_single_call")]
        calls_per_statement: u16,
        expires: u64,
    },
}
fn one_call() -> u16 {
    1
}
fn is_single_call(calls: &u16) -> bool {
    *calls == 1
}

impl Payment {
    pub fn account(&self) -> Option<&str> {
        match self {
            Self::Free => None,
            Self::Included { account, .. } | Self::HardCap { account, .. } => Some(account),
        }
    }
    pub fn validate(&self, kind: &str, at: u64) -> Result<()> {
        if let Some(account) = self.account() {
            ensure!(valid_name(account), "invalid account alias");
        }
        match self {
            Self::Free => ensure!(kind == "local", "remote requests need an allowance"),
            Self::Included {
                account,
                overages_disabled,
                expires,
            } => ensure!(
                (matches!(kind, "codex" | "cursor") && account != CLAUDE_PERSONAL
                    || (kind == "claude" && account == CLAUDE_PERSONAL))
                    && *overages_disabled
                    && *expires > at,
                "included-only access unavailable"
            ),
            Self::HardCap {
                account,
                non_reloading,
                ceiling_micros,
                calls_per_statement,
                expires,
                ..
            } => ensure!(
                matches!(kind, "claude" | "cursor")
                    && account != CLAUDE_PERSONAL
                    && *non_reloading
                    && (1..=10_000).contains(calls_per_statement)
                    && *ceiling_micros > 0
                    && *expires > at,
                "provider-enforced spending boundary unavailable"
            ),
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Endpoint {
    Local { worker: WorkerConfig },
    Codex { executable: PathBuf, home: PathBuf },
    Claude,
    ClaudeCode { home: PathBuf },
    Cursor { node: PathBuf, adapter: PathBuf },
}
impl Endpoint {
    fn request_timeout(&self) -> Duration {
        match self {
            // Leave room to verify and load weights before the worker starts
            // its separate first-response and streaming timers.
            Self::Local { .. } => {
                kithrail_inference::MAX_LOCAL_GENERATION + Duration::from_secs(240)
            }
            _ => Duration::from_secs(660),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Local { .. } => "local",
            Self::Codex { .. } => "codex",
            Self::Claude | Self::ClaudeCode { .. } => "claude",
            Self::Cursor { .. } => "cursor",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// Set by Core after checking the encrypted device registry. Imported
    /// configurations cannot select an earlier generation or its history.
    #[serde(skip)]
    pub generation: Option<Id>,
    pub id: Id,
    pub endpoint: Endpoint,
    pub payment: Payment,
    pub model: String,
    pub family: String,
    pub context: u32,
    pub skills: BTreeSet<String>,
    pub projects: BTreeSet<Id>,
    #[serde(default)]
    pub disabled: bool,
}
impl Binding {
    pub fn weight_license(&self) -> Result<Option<kithrail_core::ModelLicense>> {
        match &self.endpoint {
            Endpoint::Local { worker } => Ok(Some(kithrail_core::ModelLicense::parse(
                &worker.model_spec()?.license,
            )?)),
            _ => Ok(None),
        }
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            valid_name(&self.id)
                && self.model.len() <= 160
                && !self.model.is_empty()
                && !self.model.chars().any(char::is_control)
                && !self.family.is_empty()
                && self.family.len() <= 100
                && (1024..=2_000_000).contains(&self.context),
            "invalid model binding"
        );
        ensure!(
            self.skills.iter().all(|s| valid_name(s))
                && self.projects.iter().all(|s| valid_name(s)),
            "invalid capabilities"
        );
        self.payment.validate(self.endpoint.kind(), now())?;
        match &self.endpoint {
            Endpoint::Claude => ensure!(
                matches!(self.payment, Payment::HardCap { .. }),
                "Claude Messages needs a separate metered API grant"
            ),
            Endpoint::ClaudeCode { home } => ensure!(
                home.is_absolute()
                    && matches!(self.payment, Payment::Included { .. })
                    && self.payment.account() == Some(CLAUDE_PERSONAL)
                    && !self.skills.contains("visual"),
                "Claude Code requires a personal, included text-only grant"
            ),
            _ => (),
        }
        if let Endpoint::Local { worker } = &self.endpoint {
            let m = worker.model_spec()?;
            ensure!(
                m.name == self.model && self.family == m.family && self.context <= m.context,
                "model identity does not match signed catalog"
            );
        }
        Ok(())
    }
    pub fn alias(&self) -> String {
        format!(
            "provider/{}/{}",
            self.endpoint.kind(),
            self.payment.account().unwrap_or("local")
        )
    }
}
pub type Stream = Arc<dyn Fn(Update) + Send + Sync>;
/// A decoded and re-encoded capture from a completed visual check. No
/// provider is given a filesystem path supplied by a project or a peer.
pub struct Screenshot {
    pub check: Id,
    pub png: Vec<u8>,
}
pub fn check_images(binding: &Binding, images: &[Screenshot]) -> Result<()> {
    if images.is_empty() {
        return Ok(());
    }
    ensure!(
        matches!(binding.endpoint, Endpoint::Claude | Endpoint::Codex { .. })
            && binding.skills.contains("review")
            && binding.skills.contains("visual"),
        "visual input not authorized for this model"
    );
    ensure!(
        images.len() <= 8
            && images.iter().all(|img| valid_name(&img.check)
                && img.png.starts_with(b"\x89PNG\r\n\x1a\n")
                && img.png.len() <= 5_000_000)
            && images.iter().map(|img| img.png.len()).sum::<usize>() <= 16 * 1024 * 1024,
        "visual request exceeds review limits"
    );
    Ok(())
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Update {
    Dispatched,
    LocalLoading {
        process_id: u32,
        cpu_threads: Option<u16>,
    },
    LocalWorker {
        process_id: u32,
        load_ms: u64,
        cpu_threads: Option<u16>,
    },
    Available {
        available: bool,
    },
    Text {
        delta: String,
    },
    /// Cumulative for this request. Replace the previous reading, even if the
    /// final receipt repeats the last streamed totals.
    Usage {
        input: u64,
        output: u64,
    },
    Limits {
        status: CodexStatus,
    },
    ClaudeWindow {
        signal: RateSignal,
    },
    Tool {
        name: String,
        arguments: Value,
    },
}
/// A second admission check applies to the provider's own quota windows.
/// Account reservations remain mandatory even when percentages are known.
#[derive(Clone, Copy, Debug)]
pub struct WindowPolicy {
    pub reserve: u8,
    pub emergency: u8,
    pub urgent: bool,
}
impl Default for WindowPolicy {
    fn default() -> Self {
        Self {
            reserve: 20,
            emergency: 5,
            urgent: false,
        }
    }
}
impl WindowPolicy {
    fn permits(self, used: u64, reset: Option<u64>, minutes: Option<u64>, at: u64) -> bool {
        if self.reserve > 100 || self.emergency > self.reserve || reset.is_some_and(|end| end <= at)
        {
            return false;
        }
        let emergency = u64::from(self.emergency);
        let initial = u64::from(self.reserve);
        let fraction = if self.urgent {
            emergency
        } else if let (Some(end), Some(mins)) = (reset, minutes)
            && (1..=525600).contains(&mins)
        {
            let quarter = mins * 15;
            emergency + ((initial - emergency) * (end - at).min(quarter)).div_ceil(quarter)
        } else {
            initial
        };
        used < 100 - fraction
    }

    /// A CLI event can narrow eligibility only. It establishes no plan,
    /// billing boundary, new allowance, reset credit or spending authority.
    pub fn allows_claude(self, signal: RateSignal, at: u64) -> bool {
        if signal.denied() || (signal.state == LimitState::Warning && signal.used.is_none()) {
            return false;
        }
        self.permits(
            u64::from(signal.used.unwrap_or_default()),
            signal.resets_at,
            signal.scope.minutes(),
            at,
        )
    }
}
pub fn discard() -> Stream {
    Arc::new(|_| {})
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn binding(&self) -> &Binding;
    async fn discover(&self) -> Result<Catalog> {
        let b = self.binding();
        b.endpoint
            .discover(b.payment.account().unwrap_or("local"))
            .await
    }
    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        stream: Stream,
    ) -> Result<Completion>;
    async fn inspect(
        &self,
        prompt: &Prompt,
        images: &[Screenshot],
        token: &CancellationToken,
        s: Stream,
        _policy: WindowPolicy,
    ) -> Result<Completion> {
        ensure!(
            images.is_empty(),
            "this provider cannot inspect rendered evidence"
        );
        self.generate(prompt, token, s).await
    }
    /// A per-job CPU share never increases the configured worker limit.
    async fn prepare_cpu(&self, _threads: u16) {}
    fn cpu_interrupted(&self) {}
    fn retry_threads(&self) -> Option<u16> {
        None
    }
    async fn unload(&self) {}
}

pub struct Adapter {
    binding: Binding,
    login: Option<LoginCheck>,
    // The process retains its launch-time thread count across warm requests.
    model: Mutex<Option<(Worker, u16)>>,
    threads: std::sync::Mutex<threads::ThreadBudget>,
    cpu_share: AtomicU16,
}
impl Adapter {
    pub fn new(binding: Binding) -> Result<Self> {
        Self::checked(binding, None)
    }
    pub fn checked(binding: Binding, login: Option<LoginCheck>) -> Result<Self> {
        binding.check()?;
        Ok(Self {
            binding,
            login,
            model: Mutex::new(None),
            threads: Default::default(),
            cpu_share: AtomicU16::new(u16::MAX),
        })
    }
    fn launch_threads(&self, worker: &WorkerConfig) -> u16 {
        if worker.gpu {
            return worker.threads;
        }
        worker
            .threads
            .min(self.cpu_share.load(Ordering::Relaxed))
            .min(self.retry_threads().unwrap_or(worker.threads))
    }
    async fn request(
        &self,
        prompt: &Prompt,
        images: &[Screenshot],
        token: &CancellationToken,
        s: &Stream,
        policy: WindowPolicy,
        delivery: &dispatch::Delivery,
    ) -> Result<Completion> {
        let b = &self.binding;
        ensure!(!b.disabled, "provider disabled");
        b.check()?;
        check_images(b, images)?;
        ensure!(
            (1..=8192).contains(&prompt.max_tokens)
                && prompt.max_tokens < b.context
                && prompt.schema.is_some()
                && serde_json::to_vec(prompt)?.len() <= 1_040_000,
            "invalid generation bounds"
        );
        let dispatch = Dispatch::new(&b.payment, token, s, delivery);
        match &b.endpoint {
            Endpoint::Local { worker } => {
                let mut slot = self.model.lock().await;
                // If the future is cancelled in mid-frame, dropping the owned
                // worker prevents its reply leaking into a later request.
                let warm = slot.take();
                let count = warm
                    .as_ref()
                    .map_or_else(|| self.launch_threads(worker), |(_, n)| *n);
                // A warm slot keeps the pool from the original launch. Never
                // report the next cold retry ceiling as this call's pool.
                let cpu_threads = (!worker.gpu).then_some(count);
                let _running = cpu_threads.map(|n| threads::running(&self.threads, n));
                let mut loaded = match warm {
                    Some((w, _)) => w,
                    None => {
                        let mut config = worker.clone();
                        config.threads = count;
                        Worker::launch_observed(&config, token, |process_id| {
                            s(Update::LocalLoading {
                                process_id,
                                cpu_threads,
                            });
                        })
                        .await?
                    }
                };
                s(Update::LocalWorker {
                    process_id: loaded.process_id().context("worker exited")?,
                    load_ms: loaded.load_ms,
                    cpu_threads,
                });
                let reply = loaded
                    .generate_stream(prompt, token, |part| {
                        s(Update::Text {
                            delta: part.to_owned(),
                        });
                    })
                    .await?;
                *slot = Some((loaded, count));
                Ok(reply)
            }
            Endpoint::Codex { executable, home } => {
                codex::generate(
                    executable,
                    home,
                    &b.model,
                    prompt,
                    images,
                    dispatch.verify_login(self.login.as_ref()),
                    policy,
                )
                .await
            }
            Endpoint::Claude => claude::generate(b, prompt, images, dispatch).await,
            #[cfg(windows)]
            Endpoint::ClaudeCode { .. } => {
                anyhow::bail!("Connect Claude Code on a macOS or Linux execution peer")
            }
            #[cfg(unix)]
            Endpoint::ClaudeCode { home } => {
                let stream = Arc::clone(s);
                let selected = b.model.clone();
                let session = kithrail_claude_code::Personal::open_observed(
                    home,
                    Some(&b.model),
                    prompt.max_tokens,
                    self.login.as_deref(),
                    Some(Box::new(move |signal, before| {
                        stream(Update::ClaudeWindow { signal });
                        if before && signal.scope.applies_to(&selected) {
                            ensure!(
                                policy.allows_claude(signal, now()),
                                "Claude Code quota unavailable or reserved"
                            );
                        }
                        Ok(())
                    })),
                )
                .await?;
                let start = Instant::now();
                let reply = session
                    .answer(&serde_json::to_value(prompt)?, || {
                        dispatch.start("claude").map(|_| ())
                    })
                    .await?;
                s(Update::Text {
                    delta: reply.text.clone(),
                });
                Ok(Completion {
                    text: reply.text,
                    input: reply.input,
                    output: reply.output,
                    millis: start.elapsed().as_millis() as u64,
                    peak_mib: 0,
                })
            }
            Endpoint::Cursor { node, adapter } => {
                cursor::generate(
                    node,
                    adapter,
                    b,
                    prompt,
                    dispatch.verify_login(self.login.as_ref()),
                )
                .await
            }
        }
    }
}
/// All providers share the cancellation boundary and validate the complete
/// response before reporting a tool request.
async fn complete_request(
    endpoint: &Endpoint,
    prompt: &Prompt,
    token: &CancellationToken,
    s: &Stream,
    request: impl std::future::Future<Output = Result<Completion>> + Send,
) -> Result<Completion> {
    let output = tokio::select! {
        biased;
        _=token.cancelled()=>bail!("provider request interrupted"),
        r=timeout(endpoint.request_timeout(),request)=>r.context("provider timed out")?,
    };
    s(Update::Available {
        available: output.is_ok(),
    });
    let reply = output?;
    // A malformed structured response still consumed provider resources.
    s(Update::Usage {
        input: reply.input,
        output: reply.output,
    });
    // One transport poll can deliver both the final delta and its receipt.
    // Account for that receipt, even if a cancellation arrived in the poll.
    ensure!(!token.is_cancelled(), "provider request interrupted");
    ensure!(reply.text.len() <= 1_048_576, "provider response too large");
    let data = structured(&reply.text, prompt.schema.as_ref())?;
    ensure!(!token.is_cancelled(), "provider request interrupted");
    if let Some(name) = data["tool"].as_str().filter(|name| !name.is_empty()) {
        s(Update::Tool {
            name: name.into(),
            arguments: data["arguments"].clone(),
        });
    }
    Ok(reply)
}

#[async_trait]
impl Provider for Adapter {
    fn binding(&self) -> &Binding {
        &self.binding
    }
    async fn prepare_cpu(&self, threads: u16) {
        if let Endpoint::Local { worker } = &self.binding.endpoint
            && !worker.gpu
        {
            let next = threads.max(1).min(worker.threads);
            let previous = self.cpu_share.swap(next, Ordering::Relaxed);
            // A warm worker cannot change its thread pool. Reuse a smaller
            // one, but retire an oversized one between jobs on this model.
            if next < previous.min(worker.threads) {
                self.unload().await;
            }
        }
    }
    fn cpu_interrupted(&self) {
        if let Endpoint::Local { worker } = &self.binding.endpoint
            && !worker.gpu
        {
            self.threads
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .interrupt(
                    worker.threads.min(self.cpu_share.load(Ordering::Relaxed)),
                    Instant::now(),
                );
        }
    }
    fn retry_threads(&self) -> Option<u16> {
        if let Endpoint::Local { worker } = &self.binding.endpoint
            && !worker.gpu
        {
            let count = self
                .threads
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .current(worker.threads, Instant::now());
            return (count < worker.threads).then_some(count);
        }
        None
    }
    async fn generate(
        &self,
        prompt: &Prompt,
        token: &CancellationToken,
        s: Stream,
    ) -> Result<Completion> {
        self.inspect(prompt, &[], token, s, WindowPolicy::default())
            .await
    }
    async fn inspect(
        &self,
        prompt: &Prompt,
        images: &[Screenshot],
        token: &CancellationToken,
        s: Stream,
        policy: WindowPolicy,
    ) -> Result<Completion> {
        let delivery = dispatch::Delivery::default();
        let result = complete_request(
            &self.binding.endpoint,
            prompt,
            token,
            &s,
            self.request(prompt, images, token, &s, policy, &delivery),
        )
        .await;
        if self.binding.payment.account().is_some() {
            result.map_err(|error| delivery.finish(&s, error))
        } else {
            result
        }
    }
    async fn unload(&self) {
        if let Some((mut m, _)) = self.model.lock().await.take() {
            m.stop().await
        }
    }
}

async fn recv(input: &mut BufReader<tokio::process::ChildStdout>) -> Result<Value> {
    let mut data = vec![];
    input.take(2_097_153).read_until(b'\n', &mut data).await?;
    ensure!(
        data.len() <= 2_097_152 && data.last() == Some(&b'\n'),
        "provider disconnected or exceeded frame limit"
    );
    serde_json::from_slice(&data).context("invalid provider protocol")
}
fn stdio<'a>(cmd: &'a mut Command, empty: &Path) -> &'a mut Command {
    cmd.env_clear()
        .env("HOME", empty)
        .env("TMPDIR", empty)
        .env("XDG_CONFIG_HOME", empty)
        .env("XDG_CACHE_HOME", empty)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(empty)
        .stdout(Stdio::piped())
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn a_cpu_share_only_restricts_new_loads_and_respects_existing_backoff() -> Result<()> {
        let model = kithrail_inference::catalog()?.remove(0);
        for gpu in [false, true] {
            let worker = WorkerConfig {
                model: model.name.clone(),
                threads: 4,
                gpu,
                imported: None,
                executable: "/worker".into(),
                weights: "/weights".into(),
            };
            let adapter = Adapter::new(Binding {
                generation: None,
                id: "fixture".into(),
                endpoint: Endpoint::Local {
                    worker: worker.clone(),
                },
                payment: Payment::Free,
                model: model.name.clone(),
                family: model.family.clone(),
                context: model.context,
                skills: BTreeSet::new(),
                projects: BTreeSet::new(),
                disabled: false,
            })?;
            assert_eq!(adapter.launch_threads(&worker), 4);
            adapter.prepare_cpu(2).await;
            assert_eq!(adapter.launch_threads(&worker), if gpu { 4 } else { 2 });
            assert_eq!(adapter.retry_threads(), None);
            adapter.prepare_cpu(16).await;
            assert_eq!(adapter.launch_threads(&worker), 4);
            adapter.prepare_cpu(2).await;
            adapter.cpu_interrupted();
            adapter.prepare_cpu(16).await;
            assert_eq!(adapter.launch_threads(&worker), if gpu { 4 } else { 1 });
            assert_eq!(adapter.retry_threads(), if gpu { None } else { Some(1) });
        }
        Ok(())
    }

    #[test]
    fn extended_stream_window_applies_only_to_local_workers() {
        for hosted in [
            Endpoint::Claude,
            Endpoint::Codex {
                executable: "test".into(),
                home: "test".into(),
            },
            Endpoint::Cursor {
                node: "test".into(),
                adapter: "test".into(),
            },
        ] {
            assert_eq!(hosted.request_timeout(), Duration::from_secs(660));
        }
        let local = Endpoint::Local {
            worker: WorkerConfig {
                model: "test".into(),
                threads: 1,
                gpu: false,
                imported: None,
                executable: "test".into(),
                weights: "test".into(),
            },
        };
        assert_eq!(local.request_timeout(), Duration::from_secs(1140));
    }

    #[test]
    fn malformed_completions_can_be_distinguished_from_transport_failures() {
        let schema = json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false});
        for text in [r#"{"ok":"#, r#"{"ok":1}"#, r#"{}"#] {
            assert!(
                structured(text, Some(&schema))
                    .unwrap_err()
                    .is::<InvalidOutput>()
            );
        }
        assert!(structured(r#"{"ok":true}"#, Some(&schema)).is_ok());
        assert!(!anyhow::anyhow!("provider stopped").is::<InvalidOutput>());
    }
    #[test]
    fn old_metered_authorizations_round_trip_with_exactly_one_call() -> Result<()> {
        let mut old = json!({"kind":"hard_cap","account":"test","non_reloading":true,"ceiling_micros":30,"expires":200});
        let payment: Payment = serde_json::from_value(old.clone())?;
        payment.validate("claude", 100)?;
        assert!(matches!(
            payment,
            Payment::HardCap {
                calls_per_statement: 1,
                ..
            }
        ));
        assert_eq!(serde_json::to_value(payment)?, old);
        for value in [0, 10001] {
            old["calls_per_statement"] = json!(value);
            assert!(
                serde_json::from_value::<Payment>(old.clone())?
                    .validate("claude", 100)
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn unknown_accounts_and_overages_remain_disabled() {
        assert!(Payment::Free.validate("cursor", 0).is_err());
        let mode = Payment::Included {
            account: "a".into(),
            expires: 50,
            overages_disabled: true,
        };
        assert!(mode.validate("codex", 1).is_ok());
        assert!(mode.validate("claude", 1).is_err());
        assert!(mode.validate("codex", 50).is_err());
        let mode = Payment::HardCap {
            account: "a".into(),
            ceiling_micros: 200,
            non_reloading: false,
            calls_per_statement: 1,
            expires: 9,
        };
        assert!(mode.validate("claude", 0).is_err());
    }
}
