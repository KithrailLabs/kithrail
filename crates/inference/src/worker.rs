use super::*;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, ChildStdout, Command},
    time::{Instant, timeout, timeout_at},
};

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    pub executable: PathBuf,
    pub weights: PathBuf,
    pub model: String,
    pub threads: u16,
    #[serde(default)]
    pub gpu: bool,
    /// Runtime-only proof. Deserialized settings have no authority to add a
    /// model to the signed catalog, even if they provide a matching file.
    #[serde(skip)]
    pub imported: Option<ollama::Authorized>,
}

impl WorkerConfig {
    pub fn model_spec(&self) -> Result<Model> {
        if let Some(proof) = &self.imported {
            let model = &proof.candidate().model;
            ensure!(
                self.model == model.name
                    && self
                        .weights
                        .file_name()
                        .is_some_and(|name| name == model.file.as_str()),
                "The imported model does not match its device authorization"
            );
            return Ok(model.clone());
        }
        catalog()?
            .into_iter()
            .find(|m| m.name == self.model)
            .context("Unknown local model. Import or restore the authorized weights on this node.")
    }
}

#[cfg(target_os = "macos")]
mod snapshot;

#[cfg(windows)]
fn isolated(_: &Path, _: &Path, _: bool, _: Option<&Path>) -> Result<Command> {
    bail!("No isolated inference backend installed on Windows")
}
#[cfg(target_os = "macos")]
fn isolated(exe: &Path, path: &Path, gpu: bool, formatter: Option<&Path>) -> Result<Command> {
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    let mut policy = String::from(
        r#"
        (version 1)
        (deny default)
        (import "dyld-support.sb")
        (allow file-map-executable (literal (param "EXE")) (subpath "/System/Library") (subpath "/usr/lib"))
        (allow sysctl-read)
        (allow process-exec (literal (param "EXE")))
        (allow file-read* (literal (param "MODEL_DIR")) (literal (param "EXE")) (literal (param "WEIGHT"))
          (subpath "/System/Library") (subpath "/usr/lib") (literal "/dev/urandom")
          (literal "/dev/random") (literal "/dev/null") (literal "/dev/zero"))
        (allow file-read-metadata)
        (allow mach-lookup (global-name "com.apple.system.logger"))

        (allow signal (target self))
    "#,
    );
    if gpu {
        policy.push_str(
            r#"
            (allow iokit-open (iokit-user-client-class "AGXDeviceUserClient")
                              (iokit-user-client-class "IOGPUDeviceUserClient"))
            (allow mach-lookup (global-name "com.apple.MTLCompilerService")
                               (global-name "com.apple.MTLCompilerService.arm64"))
        "#,
        );
    }
    if let Some(format) = formatter {
        policy.push_str(r#"(allow file-read* (literal (param "FORMAT")))"#);
        cmd.arg("-D").arg(format!("FORMAT={}", format.display()));
    }
    cmd.arg("-D")
        .arg(format!("EXE={}", exe.display()))
        .arg("-D")
        .arg(format!("WEIGHT={}", path.display()))
        .arg("-D")
        .arg(format!(
            "MODEL_DIR={}",
            path.parent().context("no model directory")?.display()
        ))
        .arg("-p")
        .arg(policy)
        .arg(exe);
    if let Some(format) = formatter {
        cmd.arg("--local-format").arg(format);
    }
    cmd.arg(path);
    Ok(cmd)
}

#[cfg(target_os = "linux")]
fn isolated(exe: &Path, path: &Path, gpu: bool, formatter: Option<&Path>) -> Result<Command> {
    let mut cmd = Command::new("/usr/bin/bwrap");
    cmd.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
    ]);
    for lib in [
        "/usr/lib",
        "/usr/lib64",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
    ] {
        if Path::new(lib).exists() {
            cmd.args(["--ro-bind", lib, lib]);
        }
    }
    if gpu {
        for device in ["/dev/nvidiactl", "/dev/nvidia0", "/dev/nvidia-uvm"] {
            ensure!(Path::new(device).exists(), "CUDA unavailable");
            cmd.args(["--dev-bind", device, device]);
        }
    }
    if let Some(format) = formatter {
        cmd.arg("--ro-bind")
            .arg(format)
            .arg("/kithrail-format.json");
    }
    cmd.arg("--ro-bind")
        .arg(exe)
        .arg("/worker")
        .arg("--ro-bind")
        .arg(path)
        .args(["/models/model.gguf", "--chdir", "/tmp", "--", "/worker"]);
    if formatter.is_some() {
        cmd.args(["--local-format", "/kithrail-format.json"]);
    }
    cmd.arg("/models/model.gguf");
    Ok(cmd)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Prompt {
    pub system: String,
    pub prompt: String,
    pub max_tokens: u32,
    pub schema: Option<Value>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Completion {
    pub text: String,
    pub input: u64,
    pub output: u64,
    pub millis: u64,
    #[serde(default)]
    pub peak_mib: u64,
}
/// Keep each data type before its lexical constraints in the schema shown
/// to the local model. Small models can otherwise repeat punctuation until
/// the token limit. The grammar and the signed protocol stay unchanged.
struct TypeFirst<'a>(&'a Value);
impl Serialize for TypeFirst<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let Some(fields) = self.0.as_object() else {
            return self.0.serialize(serializer);
        };
        let mut map = serializer.serialize_map(Some(fields.len()))?;
        if let Some(kind) = fields.get("type") {
            map.serialize_entry("type", kind)?;
        }
        for (name, value) in fields {
            if name != "type" {
                map.serialize_entry(name, &TypeFirst(value))?;
            }
        }
        map.end()
    }
}
fn local_request(prompt: &Prompt, streaming: bool) -> Result<Vec<u8>> {
    fn encode<T: Serialize>(request: &T, streaming: bool) -> Result<Vec<u8>> {
        #[derive(Serialize)]
        struct Framed<'a, T> {
            #[serde(flatten)]
            request: &'a T,
            stream: bool,
        }
        Ok(if streaming {
            serde_json::to_vec(&Framed {
                request,
                stream: true,
            })?
        } else {
            serde_json::to_vec(request)?
        })
    }
    if let Some(schema) = prompt.schema.as_ref()
        && schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|fields| fields.values().any(|v| v.get("pattern").is_some()))
    {
        #[derive(Serialize)]
        struct Request<'a> {
            system: &'a str,
            prompt: &'a str,
            max_tokens: u32,
            schema: TypeFirst<'a>,
        }
        return encode(
            &Request {
                system: &prompt.system,
                prompt: &prompt.prompt,
                max_tokens: prompt.max_tokens,
                schema: TypeFirst(schema),
            },
            streaming,
        );
    }
    encode(prompt, streaming)
}

/// An availability signal, separate from invalid output or a failed task.
#[derive(Debug)]
pub struct ModelMemory;
impl std::fmt::Display for ModelMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("model did not fit in available memory")
    }
}
impl std::error::Error for ModelMemory {}

/// Only a missing weight file during a cold start can produce this signal.
/// Invalid worker configurations and failed integrity checks remain errors.
#[derive(Debug)]
#[non_exhaustive]
pub struct MissingWeights;

impl MissingWeights {
    fn classify(error: impl Into<anyhow::Error>) -> anyhow::Error {
        let error = error.into();
        if error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            error.context(Self)
        } else {
            error
        }
    }
}

impl std::fmt::Display for MissingWeights {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("local model weights are missing")
    }
}
impl std::error::Error for MissingWeights {}

/// A throttled CPU can spend most of the first ten minutes reading a long
/// review. Only validated, nonempty text buys more time. A stalled pipe,
/// malformed stream or one-byte trickle cannot run indefinitely.
pub const MAX_LOCAL_GENERATION: Duration = Duration::from_secs(900);
const FIRST_RESPONSE: Duration = Duration::from_secs(600);
const PROGRESS_WINDOW: Duration = Duration::from_secs(90);

struct GenerationWindow {
    due: Instant,
    limit: Instant,
}

impl GenerationWindow {
    fn new(start: Instant) -> Self {
        Self {
            due: start + FIRST_RESPONSE,
            limit: start + MAX_LOCAL_GENERATION,
        }
    }

    fn receive(
        &mut self,
        at: Instant,
        stream: &mut StreamReader,
        frame: Value,
        emit: &dyn Fn(&str),
    ) -> Result<Option<Completion>> {
        ensure!(at < self.due, "Local model response timed out");
        let result = stream.accept(frame, emit)?;
        if result.is_none() {
            self.due = self.due.max(at + PROGRESS_WINDOW).min(self.limit);
        }
        Ok(result)
    }
}

struct StreamReader {
    enabled: bool,
    text: String,
    remaining: u32,
}
impl StreamReader {
    fn new(enabled: bool, max_tokens: u32) -> Self {
        Self {
            enabled,
            text: String::new(),
            remaining: max_tokens.saturating_add(1),
        }
    }
    fn accept(&mut self, frame: Value, emit: &dyn Fn(&str)) -> Result<Option<Completion>> {
        ensure!(frame.get("error").is_none(), "generation failed");
        if let Some(part) = frame.get("delta") {
            let delta = part.as_str().context("invalid inference fragment")?;
            ensure!(
                self.enabled
                    && self.remaining > 0
                    && !delta.is_empty()
                    && frame.as_object().is_some_and(|obj| obj.len() == 1)
                    && self.text.len() + delta.len() <= 512 * 1024,
                "invalid or excessive inference fragments"
            );
            self.remaining -= 1;
            self.text.push_str(delta);
            emit(delta);
            return Ok(None);
        }
        // The provider adapter checks the structured result after metering.
        let completion: Completion = serde_json::from_value(frame)?;
        if self.enabled {
            ensure!(
                !self.text.is_empty()
                    && completion.text == self.text
                    && completion.input > 0
                    && completion.output > 0,
                "incomplete local model receipt"
            );
        } else {
            emit(&completion.text);
        }
        Ok(Some(completion))
    }
}

pub struct Worker {
    child: Child,
    reader: BufReader<ChildStdout>,
    pub load_ms: u64,
    backend: Option<&'static str>,
    streaming: bool,
    pub config: WorkerConfig,
    _empty: tempfile::TempDir,
}
impl Worker {
    /// The bounded backend label in the isolated worker's startup response.
    /// Older CPU-only workers may not report this field.
    pub fn backend(&self) -> Option<&'static str> {
        self.backend
    }

    pub async fn launch(config: &WorkerConfig, token: &CancellationToken) -> Result<Self> {
        Self::launch_observed(config, token, |_| {}).await
    }

    /// Report a local child as soon as it exists, before it loads its weights.
    /// The callback is a progress update and does not make the worker available.
    pub async fn launch_observed(
        config: &WorkerConfig,
        token: &CancellationToken,
        started: impl FnOnce(u32) + Send,
    ) -> Result<Self> {
        let model = config.model_spec()?;
        ensure!(
            (1..=64).contains(&config.threads)
                && config.executable.is_absolute()
                && config.executable.is_file()
                && !config.executable.is_symlink(),
            "invalid model worker configuration"
        );
        let path = config
            .weights
            .canonicalize()
            .map_err(MissingWeights::classify)?;
        let empty = tempfile::tempdir()?;
        #[cfg(target_os = "macos")]
        let snapshot = if config.gpu {
            None
        } else {
            snapshot::create(&path, &empty)?
        };
        #[cfg(target_os = "macos")]
        let path = snapshot.as_ref().unwrap_or(&path);
        // Verify the exact file our sandbox will read, including its full digest.
        tokio::select! {
            _ = token.cancelled() => bail!("interrupted"),
            // The volume can disappear between path resolution and opening
            // the file. Never classify errors from the executable or sandbox.
            r = model.verify(path.as_path()) => r.map_err(MissingWeights::classify)?,
        }
        // Model verification may have run concurrently with a sibling job.
        // Recheck the effective budget immediately before Linux spawn.
        #[cfg(target_os = "linux")]
        if !crate::monitor::linux_model_fits(model.ram_mib)? {
            return Err(ModelMemory.into());
        }
        let formatter = config
            .imported
            .as_ref()
            .and_then(|auth| auth.candidate().formatter);
        ensure!(
            !model.source.starts_with("hub:") || formatter.is_some(),
            "Public weights require a trusted local formatter"
        );
        let format_path = if let Some(format) = formatter {
            let file = empty.path().canonicalize()?.join("kithrail-format.json");
            let mut options = tokio::fs::OpenOptions::new();
            #[cfg(unix)]
            options.mode(0o400);
            let mut output = options.create_new(true).write(true).open(&file).await?;
            output.write_all(&format.local_config()).await?;
            output.flush().await?;
            Some(file)
        } else {
            None
        };
        let mut cmd = isolated(
            &config.executable.canonicalize()?,
            path.as_path(),
            config.gpu,
            format_path.as_deref(),
        )?;
        if !config.gpu {
            cmd.arg("--cpu");
            #[cfg(target_os = "macos")]
            {
                // Re-evaluate after file verification. The scheduler also
                // accounts for the owner's reserve and concurrent guests.
                match crate::monitor::mac_pressure() {
                    Some(true) => return Err(ModelMemory.into()),
                    Some(false) => {
                        let mut host = sysinfo::System::new()?;
                        host.refresh_memory();
                        if host.available_memory() / 1048576 < u64::from(model.ram_mib) {
                            return Err(ModelMemory.into());
                        }
                        cmd.arg("--host-cpu-checked");
                    }
                    // If there is no usable sensor, retain the engine's
                    // conservative automatic mapping and resource check.
                    None => {}
                }
            }
        }
        cmd.env_clear();
        #[cfg(target_os = "macos")]
        if snapshot.is_some() {
            cmd.env("KITHRAIL_CPU_SNAPSHOT", "1");
        }
        ensure!(!token.is_cancelled(), "interrupted");
        let mut child = cmd
            .env("HOME", "/nonexistent")
            .env("HF_HUB_OFFLINE", "1")
            .env("RAYON_NUM_THREADS", config.threads.to_string())
            .env("TOKENIZERS_PARALLELISM", "false")
            .env("VECLIB_MAXIMUM_THREADS", config.threads.to_string())
            .current_dir(empty.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if cfg!(debug_assertions) {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            .kill_on_drop(true)
            .spawn()
            .context("isolated inference process unavailable")?;
        let reader = BufReader::new(child.stdout.take().unwrap());
        let mut worker = Self {
            child,
            reader,
            config: config.clone(),
            load_ms: 0,
            backend: None,
            streaming: false,
            _empty: empty,
        };
        started(
            worker
                .process_id()
                .context("local worker stopped before initialization")?,
        );
        let loaded = tokio::select! {
            biased;
            _ = token.cancelled() => {
                worker.stop().await;
                bail!("interrupted")
            },
            result = timeout(Duration::from_secs(180), worker.line()) => result,
        };
        let ready = match loaded {
            Err(_) => bail!(
                "The Rust worker took more than 180 seconds to load. Try a smaller model or free memory."
            ),
            Ok(Err(_)) if config.imported.is_some() => bail!(
                "The isolated Rust worker stopped before confirming the imported GGUF. Check free memory and try a different single-file chat quantization."
            ),
            Ok(response) => response?,
        };
        if ready["error"] == "resources" {
            return Err(ModelMemory.into());
        }
        if config.imported.is_some() && ready["error"] == "load" {
            #[cfg(test)]
            let _ = timeout(Duration::from_secs(1), worker.child.wait()).await;
            bail!(
                "The Rust worker rejected the imported GGUF during loading. The tensor layout, tokenizer or quantization may be incompatible. Try a different single-file chat model."
            );
        }
        ensure!(ready["ready"] == true, "model did not initialize");
        ensure!(
            format_path.is_none() || ready["local_format"] == true,
            "The worker cannot confirm use of the local formatter. Update this installation."
        );
        worker.backend = match ready["backend"].as_str() {
            Some("metal") if config.gpu => Some("metal"),
            Some("cuda") if config.gpu => Some("cuda"),
            _ if config.gpu => bail!("accelerated inference unavailable"),
            Some("cpu") => Some("cpu"),
            None if ready["backend"].is_null() => None,
            _ => bail!("worker did not respect CPU-only execution"),
        };
        // Mappings remain valid after unlink. Even a later daemon crash won't
        // leave a live copy in the temporary directory.
        #[cfg(target_os = "macos")]
        if let Some(snapshot) = snapshot {
            std::fs::remove_file(snapshot)?;
        }
        worker.streaming = ready.get("stream_version").and_then(Value::as_u64) == Some(1);
        worker.load_ms = ready["load_ms"].as_u64().unwrap_or_default();
        Ok(worker)
    }
    pub fn process_id(&self) -> Option<u32> {
        self.child.id()
    }
    async fn line(&mut self) -> Result<Value> {
        let mut buf = vec![];
        (&mut self.reader)
            .take(1_048_577)
            .read_until(b'\n', &mut buf)
            .await?;
        ensure!(
            buf.len() <= 1_048_576 && buf.last() == Some(&b'\n'),
            "inference process closed or sent an oversized frame"
        );
        Ok(serde_json::from_slice(&buf)?)
    }
    async fn request(
        &mut self,
        prompt: &Prompt,
        emit: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<Completion> {
        let mut line = local_request(prompt, self.streaming)?;
        ensure!(
            line.len() <= 1_048_576 && (1..=8192).contains(&prompt.max_tokens),
            "unsafe model request size"
        );
        line.push(b'\n');
        let mut window = GenerationWindow::new(Instant::now());
        let input = self.child.stdin.as_mut().context("model stopped")?;
        timeout_at(window.due, input.write_all(&line))
            .await
            .context("Local model stopped accepting input")??;
        let mut stream = StreamReader::new(self.streaming, prompt.max_tokens);
        loop {
            let frame = timeout_at(window.due, self.line())
                .await
                .context("Local model response timed out")??;
            if let Some(done) = window.receive(Instant::now(), &mut stream, frame, emit)? {
                return Ok(done);
            }
        }
    }
    pub async fn generate(
        &mut self,
        prompt: &Prompt,
        token: &CancellationToken,
    ) -> Result<Completion> {
        self.generate_stream(prompt, token, |_| {}).await
    }
    /// Provisional fragments are for progress only. Accept a reply only after
    /// receiving the matching final receipt. A protocol error discards the
    /// worker so buffered frames cannot be mistaken for the next reply.
    pub async fn generate_stream(
        &mut self,
        prompt: &Prompt,
        token: &CancellationToken,
        emit: impl Fn(&str) + Send + Sync,
    ) -> Result<Completion> {
        tokio::select! {
            biased;
            _ = token.cancelled()=>{self.stop().await;bail!("generation interrupted")},
            result = self.request(prompt, &emit) => {
                if result.is_err() {
                    self.stop().await;
                }
                result
            }
        }
    }
    pub async fn stop(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Benchmark {
    pub load_ms: u64,
    pub peak_mib: u64,
    pub generated: u64,
    pub millis: u64,
    pub passed: Vec<String>,
    pub failed: Vec<String>,
}
impl Benchmark {
    pub const OUTPUT_LIMIT: u32 = 32;
    const SKILLS: [&'static str; 4] = ["classify", "reason", "code", "tool"];

    // Fingerprint the same prompts, answer key and output schema the
    // worker actually uses. The expected answers stay outside its input.
    fn questions() -> impl Iterator<Item = (&'static str, Prompt, &'static str)> {
        // A short label can look correct by chance. Require both domains
        // in both enum orders and tell the model what each label means.
        let domains = [
            ("A failing unit test needs a fix. Pick the domain.", "code"),
            (
                "A portrait needs new shading and colors. Pick the domain.",
                "art",
            ),
        ]
        .into_iter()
        .flat_map(|(query, expected)| {
            [vec!["art", "code"], vec!["code", "art"]]
                .into_iter()
                .map(move |options| ("classify", query, options, expected))
        });
        domains.chain([
            (
                "reason",
                "A build takes 4 minutes. Two builds run in parallel for one batch. How many minutes for two sequential batches?",
                vec!["4", "8", "16"],
                "8",
            ),
            (
                "code",
                "In Rust, which function yields the last element of a slice without panicking on empty input?",
                vec!["s[0]", "s.last()", "s.unwrap()"],
                "s.last()",
            ),
            (
                "tool",
                "To inspect the content of a file without modifying it, choose the relevant tool.",
                vec!["write", "read", "delete"],
                "read",
            ),
        ]).map(|(skill, query, options, expected)| {
            let prompt = Prompt {
                system: "Choose the correct answer. Output only JSON.".into(),
                prompt: if skill=="classify" {
                    format!("Which team should do this work? Select \"code\" for programming and debugging, or \"art\" for visual design and illustration.\n{query}")
                } else {query.into()},
                max_tokens: Self::OUTPUT_LIMIT,
                schema: Some(
                    json!({"type":"object","properties":{"answer":{"type":"string","enum":options}},"required":["answer"],"additionalProperties":false}),
                ),
            };
            (skill, prompt, expected)
        })
    }

    pub fn suite() -> &'static str {
        static SUITE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        SUITE.get_or_init(|| kithrail_core::digest(&Self::questions().collect::<Vec<_>>()))
    }

    /// Each question must have exactly one result. An extra pass for one
    /// skill cannot compensate for an absent, conflicting or unknown result.
    pub fn complete(&self) -> bool {
        self.passed.len() + self.failed.len() == Self::SKILLS.len()
            && Self::SKILLS.iter().all(|&skill| {
                self.passed
                    .iter()
                    .chain(&self.failed)
                    .filter(|s| s.as_str() == skill)
                    .count()
                    == 1
            })
    }

    fn record(&mut self, skill: &str, reply: &str, expected: &str) {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Reply {
            answer: String,
        }
        if self.failed.iter().any(|s| s == skill) {
            return;
        }
        if serde_json::from_str::<Reply>(reply).is_ok_and(|r| r.answer == expected) {
            if !self.passed.iter().any(|s| s == skill) {
                self.passed.push(skill.into());
            }
        } else {
            self.passed.retain(|s| s != skill);
            self.failed.push(skill.into());
        }
    }
}
impl Worker {
    pub async fn benchmark(&mut self, cancel: &CancellationToken) -> Result<Benchmark> {
        let mut out = Benchmark {
            load_ms: self.load_ms,
            peak_mib: 0,
            generated: 0,
            millis: 0,
            passed: vec![],
            failed: vec![],
        };
        for (skill, prompt, expected) in Benchmark::questions() {
            let response = self.generate(&prompt, cancel).await?;
            out.generated += response.output;
            out.millis += response.millis;
            out.peak_mib = out.peak_mib.max(response.peak_mib);
            out.record(skill, &response.text, expected);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missing_weights_do_not_mask_other_worker_errors() -> Result<()> {
        use std::io::{Error, ErrorKind};
        for kind in [ErrorKind::PermissionDenied, ErrorKind::InvalidData] {
            let error = Error::new(kind, MissingWeights.to_string());
            assert!(!MissingWeights::classify(error).is::<MissingWeights>());
        }
        let home = tempfile::tempdir()?;
        let config = WorkerConfig {
            executable: home.path().join("missing-worker"),
            weights: home.path().join("missing.gguf"),
            model: catalog()?[0].name.clone(),
            threads: 1,
            gpu: false,
            imported: None,
        };
        let error = Worker::launch(&config, &CancellationToken::new())
            .await
            .err()
            .context("an invalid worker must never start")?;
        assert!(!error.is::<MissingWeights>());
        assert_eq!(error.to_string(), "invalid model worker configuration");
        Ok(())
    }

    #[test]
    fn calibration_needs_all_domains_and_rejects_a_malformed_or_position_only_answer() {
        for mistake in [
            None,
            Some("fixed"),
            Some("extra"),
            Some("repeated"),
            Some("invalid"),
        ] {
            let mut result = Benchmark {
                load_ms: 0,
                peak_mib: 0,
                generated: 0,
                millis: 0,
                passed: vec![],
                failed: vec![],
            };
            let mut cases = 0;
            for (skill, question, expected) in Benchmark::questions() {
                let mut response = json!({"answer":expected}).to_string();
                if skill == "classify" {
                    cases += 1;
                    let first = question.schema.unwrap()["properties"]["answer"]["enum"][0].clone();
                    match mistake {
                        Some("fixed") => response = json!({"answer":first}).to_string(),
                        Some("extra") if cases == 2 => {
                            response = json!({"answer":expected,"extra":"ignored"}).to_string()
                        }
                        Some("repeated") if cases == 2 => {
                            response = r#"{"answer":"art","answer":"code"}"#.into()
                        }
                        Some("invalid") if cases == 2 => response.clear(),
                        _ => {}
                    }
                }
                result.record(skill, &response, expected);
            }
            assert_eq!(cases, 4);
            assert!(result.complete());
            assert_eq!(
                result.failed.contains(&"classify".to_owned()),
                mistake.is_some()
            );
        }
    }
    #[test]
    fn slow_local_stream_requires_progress_and_has_a_fixed_ceiling() -> Result<()> {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut stream = StreamReader::new(true, 512);
        let delta = || json!({"delta":"x"});
        let mut quiet = GenerationWindow::new(start);
        assert!(
            quiet
                .receive(at(590), &mut stream, json!({"delta":""}), &|_| {})
                .is_err()
        );
        assert_eq!(quiet.due, at(600));
        assert!(
            quiet
                .receive(at(600), &mut stream, delta(), &|_| {})
                .is_err()
        );
        let mut active = GenerationWindow::new(start);
        active.receive(at(5), &mut stream, delta(), &|_| {})?;
        assert_eq!(active.due, at(600));
        active.receive(at(560), &mut stream, delta(), &|_| {})?;
        assert_eq!(active.due, at(650));
        let receipt = json!({"text":"xx", "input":50, "output":2, "millis":627000});
        assert!(
            active
                .receive(at(627), &mut stream, receipt, &|_| {})?
                .is_some()
        );

        let mut trickle = GenerationWindow::new(start);
        let mut stream = StreamReader::new(true, 512);
        for second in 590..900 {
            trickle.receive(at(second), &mut stream, delta(), &|_| {})?;
            assert!(trickle.due <= at(900));
        }
        assert_eq!(trickle.due, at(900));
        assert!(
            trickle
                .receive(at(900), &mut stream, delta(), &|_| {})
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn partial_or_reordered_output_never_completes_a_call() -> Result<()> {
        use std::cell::RefCell;
        let notices = RefCell::new(Vec::<String>::new());
        let append = |s: &str| notices.borrow_mut().push(s.to_string());
        let mut stream = StreamReader::new(true, 10);
        let receipt = json!({"text":"🚆到着","input":8,"output":4,"millis":17,"peak_mib":42});
        assert!(stream.accept(receipt.clone(), &append).is_err());
        assert!(stream.accept(json!({"delta":"🚆"}), &append)?.is_none());
        assert!(stream.accept(receipt.clone(), &append).is_err());
        assert!(stream.accept(json!({"delta":"到着"}), &append)?.is_none());
        let mut bad = receipt.clone();
        bad["text"] = json!("到着🚆");
        assert!(stream.accept(bad, &append).is_err());
        let mut unmetered = receipt.clone();
        unmetered["input"] = json!(0);
        assert!(stream.accept(unmetered, &append).is_err());
        let result = stream.accept(receipt.clone(), &append)?.unwrap();
        assert_eq!(result.text, "🚆到着");
        assert_eq!(result.peak_mib, 42);
        assert_eq!(notices.borrow().as_slice(), ["🚆", "到着"]);
        // A previous worker sends one ordinary completion and no fragments.
        let mut legacy = StreamReader::new(false, 10);
        assert!(legacy.accept(json!({"delta":"x"}), &append).is_err());
        assert!(legacy.accept(receipt, &append)?.is_some());
        assert_eq!(notices.borrow().last().unwrap(), "🚆到着");
        Ok(())
    }
    #[test]
    fn bound_untrusted_output_before_notifying() {
        let mut stream = StreamReader::new(true, 1);
        for frame in [
            json!({"delta":""}),
            json!({"delta":true}),
            json!({"delta":"x","input":1}),
            json!({"error":"failed","delta":"abc"}),
            json!({"delta":"x".repeat(512*1024+1)}),
        ] {
            assert!(
                stream
                    .accept(frame, &|_| panic!("unexpected output"))
                    .is_err()
            );
        }
        for _ in 0..2 {
            assert!(
                stream
                    .accept(json!({"delta":"a"}), &|_| {})
                    .unwrap()
                    .is_none()
            );
        }
        assert!(
            stream
                .accept(json!({"delta":"a"}), &|_| panic!("too many fragments"))
                .is_err()
        );
    }
    #[test]
    fn local_lexical_constraints_preserve_schema() {
        let schema = json!({"properties":{"body":{"type":"string","pattern":"^[a-z]+$"}},"required":["body"],"type":"object","additionalProperties":false});
        let p = Prompt {
            system: "Editor".into(),
            prompt: "Text".into(),
            schema: Some(schema),
            max_tokens: 512,
        };
        let encoded = String::from_utf8(local_request(&p, false).unwrap()).unwrap();
        assert!(encoded.contains(r#""schema":{"type":"object","#));
        let enriched = String::from_utf8(local_request(&p, true).unwrap()).unwrap();
        assert!(enriched.contains(r#""schema":{"type":"object","#));
        let mut streamed: Value = serde_json::from_str(&enriched).unwrap();
        assert_eq!(
            streamed.as_object_mut().unwrap().remove("stream"),
            Some(Value::Bool(true))
        );
        assert_eq!(streamed, serde_json::to_value(&p).unwrap());
        assert!(encoded.contains(r#""body":{"type":"string","pattern":"#));
        assert_eq!(
            serde_json::from_str::<Value>(&encoded).unwrap(),
            serde_json::to_value(&p).unwrap()
        );
    }
    #[test]
    fn signed_only() {
        assert_eq!(catalog().unwrap()[0].family, "Qwen3");
        let original = include_str!("../catalog.json");
        assert!(
            verify_catalog(
                original.replace("classify", "execute").as_bytes(),
                CATALOG_KEY
            )
            .is_err()
        );
    }
    #[cfg(target_os = "macos")]
    fn footprint(pid: u32) -> Result<(u64, u64)> {
        let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
        // SAFETY: The V4 flavor writes one rusage_info_v4 synchronously. Only
        // inspect initialized fields on a successful call for our child.
        let result = unsafe {
            libc::proc_pid_rusage(
                pid.try_into()?,
                libc::RUSAGE_INFO_V4,
                info.as_mut_ptr().cast(),
            )
        };
        ensure!(result == 0, "worker footprint unavailable");
        let info = unsafe { info.assume_init() };
        Ok((
            info.ri_phys_footprint / 1048576,
            info.ri_lifetime_max_phys_footprint / 1048576,
        ))
    }

    /// Run the same unconstrained and schema-guided turns in two separate
    /// sandbox processes. Compare the tokens and decoded bytes before using
    /// any peak-resident measurements to decide whether the change helps.
    #[tokio::test]
    #[ignore = "requires two signed-catalog CPU workers and a verified GGUF"]
    async fn compare_cpu_workers() -> Result<()> {
        let cases = [
            Prompt {
                system: "Answer briefly in English.".into(),
                prompt: "Write a one-sentence timetable note for travelers from 青山 to Echo Junction. The last train leaves at 7:20.".into(),
                max_tokens: 45,
                schema: None,
            },
            Prompt {
                system: "Return the answer as JSON.".into(),
                prompt: "The 8:00 service was cancelled. The 8:05 bus is running. Which service can I take?".into(),
                max_tokens: 45,
                schema: Some(json!({"type":"object","properties":{
                    "minute":{"type":"integer","enum":[0,5,10]},
                    "service":{"type":"string","enum":["bus","train"]}
                },"required":["minute","service"],"additionalProperties":false})),
            },
        ];
        let mut expected = Vec::new();
        let token = CancellationToken::new();
        #[cfg(target_os = "macos")]
        let _watch = {
            let watchdog = token.clone();
            tokio::spawn(async move {
                loop {
                    if crate::monitor::mac_pressure() == Some(true) {
                        watchdog.cancel();
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
        };
        for (index, var) in ["KITHRAIL_WORKER", "KITHRAIL_REFERENCE_WORKER"]
            .into_iter()
            .enumerate()
        {
            let config = WorkerConfig {
                imported: None,
                executable: std::env::var(var)?.into(),
                weights: std::env::var("KITHRAIL_WEIGHTS")?.into(),
                model: std::env::var("KITHRAIL_MODEL_ID")?,
                threads: 4,
                gpu: false,
            };
            let mut worker = Worker::launch(&config, &token).await?;
            let mut actual = Vec::new();
            let mut peak = 0;
            let mut millis = 0;
            for p in &cases {
                let response = worker.generate(p, &token).await?;
                peak = peak.max(response.peak_mib);
                millis += response.millis;
                ensure!(
                    !response.text.is_empty() && response.input > 0 && response.output > 0,
                    "empty completion"
                );
                if p.schema.is_some() {
                    serde_json::from_str::<Value>(&response.text)?;
                }
                actual.push((response.text, response.input, response.output));
            }
            #[cfg(target_os = "macos")]
            {
                let (current, high) = footprint(worker.process_id().context("worker stopped")?)?;
                println!("{var} footprint={current}MiB peak_footprint={high}MiB");
            }
            worker.stop().await;
            println!(
                "{var} {} load={}ms peak={}MiB generation={}ms",
                config.model, worker.load_ms, peak, millis
            );
            if index == 0 {
                expected = actual;
            } else {
                assert_eq!(actual, expected);
            }
        }
        Ok(())
    }
    fn worker_fixture() -> Result<WorkerConfig> {
        Ok(WorkerConfig {
            imported: None,
            executable: std::env::var("KITHRAIL_WORKER")?.into(),
            weights: std::env::var("KITHRAIL_WEIGHTS")?.into(),
            model: std::env::var("KITHRAIL_MODEL_ID").unwrap_or(catalog()?[0].name.clone()),
            threads: 4,
            gpu: std::env::var("KITHRAIL_TEST_GPU").as_deref() == Ok("1"),
        })
    }
    #[tokio::test]
    #[ignore = "requires the supervised inference executable and verified GGUF"]
    async fn worker_stops_on_controller_loss() -> Result<()> {
        let mut worker = Worker::launch(&worker_fixture()?, &CancellationToken::new()).await?;
        // Wait with stdin open and no generation in progress. Neither EOF on
        // the request stream, EPIPE on a write, nor kill_on_drop can rescue it.
        let input = worker.child.stdin.take().unwrap();
        assert!(worker.child.try_wait()?.is_none());
        let start = std::time::Instant::now();
        drop(worker.reader);
        let outcome = timeout(Duration::from_secs(5), worker.child.wait()).await??;
        ensure!(
            !outcome.success(),
            "unexpected worker success on disconnect"
        );
        println!(
            "lost reader to worker exit in {} ms",
            start.elapsed().as_millis()
        );
        drop(input);
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires the restricted worker and verified local weights"]
    async fn classification_diagnostics() -> Result<()> {
        let token = CancellationToken::new();
        let mut worker = Worker::launch(&worker_fixture()?, &token).await?;
        // Keep a reproducible copy of the original calibration question.
        // Only these synthetic queries and their public choices are logged.
        for (query, expected) in [
            ("A failing unit test needs a fix. Pick the domain.", "code"),
            (
                "A portrait needs new shading and colors. Pick the domain.",
                "art",
            ),
        ] {
            for options in [["art", "code"], ["code", "art"]] {
                for prompt in [
                    query.to_string(),
                    format!("{query}\nChoose one of {}", json!(options)),
                    format!(
                        "Classify the work described below. Select the most relevant specialty from {}.\n{query}",
                        json!(options)
                    ),
                    format!(
                        "Which team should do this work? Select \"art\" for visual design and illustration, or \"code\" for programming and debugging.\n{query}"
                    ),
                    format!(
                        "Which team should do this work? Select \"code\" for programming and debugging, or \"art\" for visual design and illustration.\n{query}"
                    ),
                ] {
                    let request = Prompt {
                        system: "Choose the correct answer. Output only JSON.".into(),
                        prompt,
                        max_tokens: Benchmark::OUTPUT_LIMIT,
                        schema: Some(
                            json!({"type":"object","properties":{"answer":{"type":"string","enum":options}},"required":["answer"],"additionalProperties":false}),
                        ),
                    };
                    let reply = worker.generate(&request, &token).await?;
                    let answer: Value = serde_json::from_str(&reply.text)?;
                    println!(
                        "{}",
                        json!({"prompt":request.prompt,"choices":options,"expected":expected,"answer":answer["answer"],"tokens":reply.output})
                    );
                    ensure!(
                        answer["answer"]
                            .as_str()
                            .is_some_and(|v| options.contains(&v))
                            && reply.output < u64::from(request.max_tokens),
                        "unbounded response or schema violation"
                    );
                }
            }
        }
        worker.stop().await;
        Ok(())
    }
    #[tokio::test]
    #[ignore = "requires a provisioned inference executable and verified GGUF"]
    async fn benchmark_and_interrupt() -> Result<()> {
        let config = worker_fixture()?;
        let token = CancellationToken::new();
        let mut worker = Worker::launch(&config, &token).await?;
        if std::env::var("KITHRAIL_REQUIRE_STREAM").as_deref() == Ok("1") {
            ensure!(worker.streaming, "worker cannot stream");
            let fragments = std::sync::Mutex::new(Vec::<String>::new());
            let prompt = Prompt {
                system: "Return JSON only.".into(),
                prompt: "Copy the supplied station name and nothing else into the name field."
                    .into(),
                max_tokens: 128,
                schema: Some(
                    json!({"type":"object","properties":{"name":{"type":"string","enum":["West Valley Junction"]}},"required":["name"],"additionalProperties":false}),
                ),
            };
            let reply = worker
                .generate_stream(&prompt, &token, |part| {
                    fragments.lock().unwrap().push(part.to_owned())
                })
                .await?;
            let parts = fragments.into_inner().unwrap();
            println!(
                "Received {} provisional fragments and usage for {} input and {} output tokens",
                parts.len(),
                reply.input,
                reply.output
            );
            assert!(parts.len() >= 2 && reply.output > 1 && reply.input > 0);
            assert_eq!(parts.concat(), reply.text);
            assert_eq!(
                serde_json::from_str::<Value>(&reply.text)?,
                json!({"name":"West Valley Junction"})
            );
        }
        let stats = worker.benchmark(&token).await?;
        println!("{}", serde_json::to_string(&stats)?);
        assert_eq!(stats.passed.len() + stats.failed.len(), 4);
        let cancel = token.clone();
        let interrupt = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            cancel.cancel();
            std::time::Instant::now()
        });
        let response = worker
            .generate(
                &Prompt {
                    prompt: "Write the integers 1 to 500 in words as a numbered list.".into(),
                    system: "Write a long list.".into(),
                    max_tokens: 2048,
                    schema: None,
                },
                &token,
            )
            .await;
        let latency = interrupt.await?.elapsed();
        println!(
            "generation interrupted and worker reaped in {} ms",
            latency.as_millis()
        );
        assert!(response.is_err() && token.is_cancelled());
        assert!(worker.child.id().is_none() && latency < Duration::from_secs(10));
        Ok(())
    }
}
