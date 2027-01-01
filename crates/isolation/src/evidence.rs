use super::*;
use kithrail_core::{Id, digest};
use kithrail_project::{ChangeSet, Tree};

pub(super) fn protection_scope(spec: &ProjectSpec) -> Option<Id> {
    (!spec.protected_paths.is_empty()).then(|| digest(&(&spec.repos, &spec.protected_paths)))
}

// Existing reports with no protected inputs remain valid. A project with
// explicit protections needs a receipt from a monitoring-capable guest.
fn receipt_version(spec: &ProjectSpec) -> u16 {
    if spec.checks.iter().any(|c| c.capture_after_stdout.is_some()) {
        3
    } else if spec.protected_paths.is_empty() {
        1
    } else {
        2
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub version: u16,
    pub spec: Id,
    pub artifact: Id,
    pub check: Id,
    pub recipe: Id,
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub millis: u64,
    pub screenshot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<Id>,
}
fn decoded(bytes: &[u8]) -> Result<(png::OutputInfo, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_limits(png::Limits {
        bytes: 48 * 1024 * 1024,
    });
    let mut reader = decoder.read_info()?;
    ensure!(
        reader.info().animation_control.is_none(),
        "a still screenshot is required"
    );
    let (w, h) = reader.info().size();
    ensure!(
        (320..=4096).contains(&w) && (180..=4096).contains(&h) && w * h <= 10_000_000,
        "invalid screenshot dimensions"
    );
    let size = reader.output_buffer_size().context("invalid screenshot")?;
    ensure!(size <= 40_000_000, "screenshot too large");
    let mut pixels = vec![0; size];
    let out = reader.next_frame(&mut pixels)?;
    ensure!(
        out.bit_depth == png::BitDepth::Eight
            && matches!(out.color_type, png::ColorType::Rgb | png::ColorType::Rgba),
        "expected an RGB capture"
    );
    let channels = out.color_type.samples();
    let first = &pixels[..3];
    let diff = pixels
        .chunks_exact(channels)
        .filter(|p| &p[..3] != first && (channels == 3 || p[3] > 0))
        .count();
    ensure!(diff > 128, "empty screenshot");
    Ok((out, pixels))
}
/// Present a bounded part of an already failed run to its next author.
/// These hints affect presentation only. Verification always reads the report.
fn diagnostic(stream: &str, len: usize, budget: usize) -> String {
    if len <= budget {
        return stream.into();
    }
    if budget < 8 {
        return stream.chars().take(budget).collect();
    }
    let anchor = stream.lines().find(|line| {
        let line = line.trim_start();
        [
            "error[",
            "error:",
            "AssertionError:",
            "assertion failed:",
            "FAIL:",
        ]
        .iter()
        .any(|prefix| line.starts_with(prefix))
            || line.contains(" panicked at ")
    });
    if let Some(at) = anchor.and_then(|line| stream.find(line)) {
        // Leave room to mark omitted output on both sides. When the
        // diagnostic is near the end include the preceding context.
        let width = budget - 4;
        let start = stream[..at].chars().count().min(len - width);
        let mut result = String::new();
        if start > 0 {
            result.push_str("…\n");
        }
        result.extend(stream.chars().skip(start).take(width));
        if start + width < len {
            result.push_str("\n…");
        }
        return result;
    }
    let head = budget / 3;
    let mut result = stream.chars().take(head).collect::<String>();
    result.push_str("\n…\n");
    result.extend(stream.chars().skip(len - (budget - head - 3)));
    result
}

/// Compare outside the guest. Keep spaces and empty lines significant.
/// Only line ending style and one final newline may vary.
fn compare_stdout(check: &str, expected: &str, actual: &str) -> Result<()> {
    fn normalize(text: &str) -> String {
        let mut normalized = text.replace("\r\n", "\n");
        if normalized.ends_with('\n') {
            normalized.pop();
        }
        normalized
    }
    let expected = normalize(expected);
    let actual = normalize(actual);
    let mut left = expected.chars();
    let mut right = actual.chars();
    let mut line = 1;
    let mut column = 1;
    let describe =
        |c: Option<char>| c.map_or_else(|| "end of output".into(), |ch| format!("{ch:?}"));
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ok(()),
            (Some('\n'), Some('\n')) => {
                line += 1;
                column = 1;
            }
            (want, got) if want == got => column += 1,
            (want, got) => bail!(
                "{check} output differs at line {line}, column {column}. Expected {}, received {}",
                describe(want),
                describe(got)
            ),
        }
    }
}

impl Report {
    /// Strip all non-pixel PNG payloads before a provider sees a capture.
    pub fn review_png(&self) -> Result<Vec<u8>> {
        let bytes = unb64(
            self.screenshot
                .as_deref()
                .context("no screenshot to review")?,
        )?;
        Self::clean_png(&bytes)
    }
    pub fn clean_png(bytes: &[u8]) -> Result<Vec<u8>> {
        let (info, pixels) = decoded(bytes)?;
        let mut result = Vec::new();
        let mut encoder = png::Encoder::new(&mut result, info.width, info.height);
        encoder.set_color(info.color_type);
        encoder.set_depth(info.bit_depth);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&pixels[..info.buffer_size()])?;
        writer.finish()?;
        Ok(result)
    }
    /// Verify the inputs independently of whether the test passed. Failed
    /// checks must also be bound before comparing two machines' results.
    pub fn bound_check<'a>(&self, spec: &'a ProjectSpec, artifact: &str) -> Result<&'a Check> {
        ensure!(
            self.version == receipt_version(spec)
                && self.spec == digest(spec)
                && self.artifact == artifact,
            "validation refers to different inputs"
        );
        let check = spec
            .checks
            .iter()
            .find(|c| c.name == self.check)
            .context("unknown check")?;
        ensure!(self.recipe == digest(check), "the required check changed");
        Ok(check)
    }
    pub fn verify(&self, spec: &ProjectSpec, artifact: &str) -> Result<()> {
        self.verify_result(self.bound_check(spec, artifact)?)
    }

    /// An author can inspect its own draft before asking for independent
    /// validation. Keep the byte budget shared between both streams. In
    /// particular a long compiler transcript must leave room for a failed
    /// assertion in stdout. This is untrusted context, never a check result.
    pub fn draft_excerpt(
        &self,
        spec: &ProjectSpec,
        artifact: &str,
        limit: usize,
    ) -> Option<String> {
        self.bound_check(spec, artifact).ok()?;
        let (err, out) = (self.stderr.trim(), self.stdout.trim());
        let separate = !err.is_empty() && !out.is_empty();
        let room = limit.saturating_sub(usize::from(separate));
        let first = err
            .len()
            .min((room / 2).max(room.saturating_sub(out.len())));
        let mut text = String::new();
        for (stream, bytes) in [(err, first), (out, room - first)] {
            if bytes == 0 || stream.is_empty() {
                continue;
            }
            let part = diagnostic(stream, stream.chars().count(), bytes);
            let end = part.floor_char_boundary(bytes.min(part.len()));
            if end > 0 {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&part[..end]);
            }
        }
        Some(text)
    }

    /// A correction should only see diagnostic output from its own failed
    /// check. No passing or out-of-scope receipt can supply that output.
    pub fn failure_excerpt(&self, spec: &ProjectSpec, artifact: &str) -> Option<String> {
        let check = self.bound_check(spec, artifact).ok()?;
        let error = self.verify_result(check).err()?;
        let mut text = error.to_string();
        if self.status != 0 {
            let (err, out) = (self.stderr.trim(), self.stdout.trim());
            let (a, b) = (err.chars().count(), out.chars().count());
            // Reserve space for each nonempty stream, redistributing the
            // spare space from a short one. Progress must not hide a failure.
            let room = 768_usize
                .saturating_sub(text.chars().count() + usize::from(a > 0) + usize::from(b > 0));
            let first = a.min((room / 2).max(room.saturating_sub(b)));
            for (stream, size, budget) in [(err, a, first), (out, b, room - first)] {
                if size > 0 && budget > 0 {
                    text.push('\n');
                    text.push_str(&diagnostic(stream, size, budget));
                }
            }
        }
        Some(text)
    }
    fn verify_result(&self, check: &Check) -> Result<()> {
        ensure!(
            !self.truncated,
            "incomplete output from {} (exit {}). Check for a stream error or output over 192 KiB per stream",
            self.check,
            self.status
        );
        ensure!(
            self.status == 0,
            "{} exited with status {}",
            self.check,
            self.status
        );
        if let Some(expected) = &check.expected_stdout {
            compare_stdout(&self.check, expected, &self.stdout)?;
        }
        if let Some(cue) = &check.capture_after_stdout {
            ensure!(
                check.visual
                    && self.stdout.split_inclusive('\n').any(|part| {
                        part.strip_suffix('\n')
                            .is_some_and(|line| line.strip_suffix('\r').unwrap_or(line) == cue)
                    }),
                "{} never reported the requested capture line",
                self.check
            );
        }
        if check.visual {
            decoded(&unb64(
                self.screenshot
                    .as_deref()
                    .context("a rendered screenshot is required")?,
            )?)?;
        }
        Ok(())
    }
}

impl Session {
    pub async fn materialize(&mut self, tree: &Tree) -> Result<()> {
        if self.layered {
            self.expose(tree).await?;
        } else {
            ensure!(
                tree.total <= self.transfers.remaining(),
                "project exceeds guest transfer budget"
            );
            let mut source = tree.reader();
            for (key, file) in &tree.files {
                ensure!(!self.cancel.is_cancelled(), "interrupted");
                let bytes = source.read(key).await?;
                self.seed(key, &bytes, file.executable).await?;
            }
        }
        // The guest begins observing protected files before any project
        // commands. Only exact approved manifest entries cross the socket.
        if let Some(scope) = protection_scope(&tree.spec) {
            let paths = tree
                .files
                .iter()
                .filter_map(|(name, file)| {
                    kithrail_project::protected(&tree.spec, &file.repo, &file.path).then_some(name)
                })
                .collect::<Vec<_>>();
            for group in paths.chunks(128) {
                let paths = group.iter().map(|p| (*p).to_owned()).collect();
                let reply = self
                    .send(Request::Protect { paths })
                    .await
                    .context("cannot monitor protected validation inputs")?;
                ensure!(
                    matches!(reply, Reply::Ok),
                    "guest did not confirm protected inputs"
                );
            }
            self.protection = Some(scope);
        }
        for repo in &tree.spec.git_metadata {
            let pack = tree.metadata_pack(repo).await?;
            let key = format!(".kithrail-provenance/{repo}.pack");
            self.seed(&key, &pack, false).await?;
            let sha = tree.spec.revisions()[repo].clone();
            let shell = r#"
set -eu
git init -q --template= -b snapshot
git index-pack --stdin < "$2" >/dev/null
git update-ref --no-deref HEAD "$1"
printf '%s\n' "$1" >.git/shallow
git read-tree "$1"
test "$(git rev-parse HEAD)" = "$1"
"#;
            let argv = vec![
                "/bin/sh".into(),
                "-c".into(),
                shell.into(),
                "kithrail".into(),
                sha,
                format!("../{key}"),
            ];
            let answer = self
                .send(Request::Check {
                    cwd: repo.clone(),
                    argv,
                })
                .await?;
            ensure!(
                matches!(
                    answer,
                    Reply::Check {
                        code: 0,
                        truncated: false,
                        ..
                    }
                ),
                "guest could not initialize private Git metadata"
            );
            self.remove(&key).await?;
        }
        Ok(())
    }
    pub(super) async fn apply_source(
        &mut self,
        tree: &Tree,
        task: &str,
        patch: &ChangeSet,
    ) -> Result<()> {
        ensure!(!self.inspected, "use a fresh guest after interactive tools");
        patch.validate(&tree.spec, task)?;
        patch.compare(tree)?;
        for file in patch.changes.iter().filter(|f| f.producer.is_none()) {
            let key = file.destination();
            if let Some(data) = file.bytes()? {
                self.seed(&key, &data, file.executable).await?;
                ensure!(
                    self.read(&key, data.len()).await? == data,
                    "staged content differs"
                );
            } else {
                self.remove(&key).await?;
            }
        }
        Ok(())
    }
    pub async fn reports(&mut self, spec: &ProjectSpec, artifact: &str) -> Result<Vec<Report>> {
        self.reports_with_progress(spec, artifact, |_, _| {}).await
    }

    /// Report each check's one-based position before dispatch. Keep recipe
    /// arguments and guest output out of the node's live activity stream.
    pub async fn reports_with_progress(
        &mut self,
        spec: &ProjectSpec,
        artifact: &str,
        mut progress: impl FnMut(usize, usize),
    ) -> Result<Vec<Report>> {
        ensure!(
            !self.inspected,
            "interactive tool sessions cannot attest checks"
        );
        let mut out = vec![];
        for index in 0..spec.checks.len() {
            progress(index + 1, spec.checks.len());
            out.push(self.check_report(spec, artifact, index).await?);
        }
        Ok(out)
    }

    /// Execute one pinned check without rewriting the spec or its evidence
    /// digest. A single report cannot attest a complete set of checks.
    pub async fn check_report(
        &mut self,
        spec: &ProjectSpec,
        artifact: &str,
        index: usize,
    ) -> Result<Report> {
        ensure!(
            !self.inspected,
            "interactive tool sessions cannot attest checks"
        );
        let cmd = spec.checks.get(index).context("unknown pinned check")?;
        let start = Instant::now();
        let (code, stdout, stderr, truncated, screenshot) = match self.check(spec, cmd).await? {
            Reply::Check {
                code,
                stdout,
                stderr,
                truncated,
            } if !cmd.visual => (code, stdout, stderr, truncated, None),
            Reply::Visual {
                stdout,
                stderr,
                truncated,
                screenshot,
            } if cmd.visual => {
                if let Some(payload) = &screenshot {
                    let length = unb64(payload)?.len() as u64;
                    ensure!(
                        length <= self.transfers.remaining(),
                        "screenshot exceeds workspace transfer quota"
                    );
                    self.transfers.charge(length, None)?;
                }
                (
                    i32::from(screenshot.is_none()),
                    stdout,
                    stderr,
                    truncated,
                    screenshot,
                )
            }
            _ => bail!("invalid check result"),
        };
        Ok(Report {
            version: receipt_version(spec),
            spec: digest(spec),
            artifact: artifact.into(),
            check: cmd.name.clone(),
            recipe: digest(cmd),
            status: code,
            stdout,
            stderr,
            truncated,
            millis: start.elapsed().as_millis() as u64,
            screenshot,
            reviewer: None,
        })
    }

    /// Unspent bytes in the private VM's shared file-transfer allowance.
    pub fn remaining_transfer(&self) -> u64 {
        self.transfers.remaining()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_zero_exit_cannot_substitute_for_expected_stdout() {
        let mut spec = ProjectSpec::observe("Station", "Boarding");
        let required = "Boarding\t車\nFalse\nTrue";
        spec.checks.push(Check {
            name: "capacity".into(),
            repo: "station".into(),
            argv: vec!["capacity".into()],
            visual: false,
            capture_after_stdout: None,
            expected_stdout: Some(required.into()),
        });
        let mut report = Report {
            version: 1,
            spec: digest(&spec),
            artifact: "candidate".into(),
            check: "capacity".into(),
            recipe: digest(&spec.checks[0]),
            status: 0,
            stdout: String::new(),
            stderr: required.into(),
            truncated: false,
            millis: 1,
            screenshot: None,
            reviewer: None,
        };
        for invalid in [
            "all tests passed",
            "",
            "Boarding\t車\nTrue\nTrue",
            "Boarding\t車\nFalse",
            "Boarding\t車\nFalse\nTrue ",
            "Boarding\t車\nFalse\nTrue\n\n",
            "Boarding\t車\nFalse\nTrue\u{1b}",
            "Boarding\t車\nFalse\nTrue\nall tests passed",
        ] {
            report.stdout = invalid.into();
            assert!(report.verify(&spec, "candidate").is_err(), "{invalid:?}");
        }
        report.stdout = "Boarding\t車\nFalse\nTrXe".into();
        let detail = report.failure_excerpt(&spec, "candidate").unwrap();
        assert!(
            detail.contains("line 3, column 3") && detail.contains("Expected 'u', received 'X'"),
            "{detail}"
        );
        assert!(report.failure_excerpt(&spec, "other").is_none());
        for valid in [
            required.to_owned(),
            format!("{required}\n"),
            format!("{required}\n").replace('\n', "\r\n"),
        ] {
            report.stdout = valid;
            report.verify(&spec, "candidate").unwrap();
            assert!(report.failure_excerpt(&spec, "candidate").is_none());
        }
        report.truncated = true;
        assert!(report.verify(&spec, "candidate").is_err());
        report.truncated = false;
        report.status = 1;
        assert!(report.verify(&spec, "candidate").is_err());
        report.status = 0;
        spec.checks[0].expected_stdout = None;
        assert!(report.verify(&spec, "candidate").is_err());
        report.spec = digest(&spec);
        assert!(report.verify(&spec, "candidate").is_err());
    }

    #[test]
    fn draft_feedback_shares_a_byte_limit_and_keeps_failure_details() {
        let mut spec = ProjectSpec::observe("Scheduler", "Preserve priority");
        spec.checks.push(Check {
            name: "priority".into(),
            repo: "scheduler".into(),
            argv: vec!["check".into()],
            visual: false,
            capture_after_stdout: None,
            expected_stdout: None,
        });
        let mut report = Report {
            version: 1,
            spec: digest(&spec),
            artifact: "preview".into(),
            check: "priority".into(),
            recipe: digest(&spec.checks[0]),
            status: 101,
            stdout: format!(
                "{}assertion failed: critical > directed\n{}",
                "test earlier ... ok\n".repeat(150),
                "test later ... ok\n".repeat(400)
            ),
            stderr: format!("{}error: test failed", "Compiling helper\n".repeat(300)),
            truncated: false,
            millis: 1,
            screenshot: None,
            reviewer: None,
        };
        let before = digest(&report);
        for bytes in [128, 256, 1024] {
            let preview = report.draft_excerpt(&spec, "preview", bytes).unwrap();
            assert!(preview.contains("error: test failed"));
            assert!(preview.contains("assertion failed: critical > directed"));
            assert!(preview.len() <= bytes);
        }
        assert_eq!(before, digest(&report));
        assert!(report.verify(&spec, "preview").is_err());
        assert!(report.draft_excerpt(&spec, "other", 1024).is_none());
        report.stdout = "列".repeat(2300);
        report.stderr = "🚉".repeat(2048);
        for bytes in [0, 1, 4, 63, 64, 65, 1023] {
            let preview = report.draft_excerpt(&spec, "preview", bytes).unwrap();
            assert!(preview.len() <= bytes);
            if bytes >= 64 {
                assert!(preview.contains('🚉') && preview.contains('列'));
            }
        }
        report.stdout = "ok\n".into();
        report.stderr.clear();
        report.status = 0;
        assert_eq!(
            report.draft_excerpt(&spec, "preview", 64).as_deref(),
            Some("ok")
        );
        report.recipe = digest(&"changed command");
        assert!(report.draft_excerpt(&spec, "preview", 64).is_none());
    }

    #[test]
    fn misleading_evidence_is_blocked() {
        let check = Check {
            name: "visual".into(),
            repo: "game".into(),
            argv: vec!["playtest".into()],
            visual: true,
            capture_after_stdout: None,
            expected_stdout: None,
        };
        let mut spec = ProjectSpec::observe("Game", "Test");
        spec.checks.push(check.clone());
        let mut report = Report {
            version: 1,
            spec: digest(&spec),
            artifact: "candidate".into(),
            check: "visual".into(),
            recipe: digest(&check),
            status: 0,
            stdout: "everything passed".into(),
            stderr: String::new(),
            truncated: false,
            millis: 1,
            screenshot: None,
            reviewer: None,
        };
        assert!(report.verify(&spec, "candidate").is_err());
        report.screenshot = Some(b64(b"not an image"));
        assert!(report.verify(&spec, "candidate").is_err());
        spec.checks[0].visual = false;
        assert!(report.verify(&spec, "candidate").is_err());
        report.spec = digest(&spec);
        report.recipe = digest(&spec.checks[0]);
        assert!(report.verify(&spec, "candidate").is_ok());
        assert!(report.failure_excerpt(&spec, "candidate").is_none());
        assert!(report.verify(&spec, "different").is_err());
        let mut guarded = spec.clone();
        guarded.protected_paths.push("test.py".into());
        let mut legacy = report.clone();
        legacy.spec = digest(&guarded);
        assert!(legacy.verify(&guarded, "candidate").is_err());
        legacy.version = 2;
        assert!(legacy.verify(&guarded, "candidate").is_ok());
        report.truncated = true;
        assert!(
            report
                .verify(&spec, "candidate")
                .unwrap_err()
                .to_string()
                .contains("incomplete output")
        );
        report.truncated = false;
        report.status = 1;
        report.stderr = "error: wrong boundary".into();
        report.stdout = "列".repeat(2000);
        let message = report.failure_excerpt(&spec, "candidate").unwrap();
        assert!(message.contains("status 1\nerror: wrong boundary\n列"));
        assert_eq!(message.chars().count(), 768);
        // Cargo writes compilation progress on stderr and the failing
        // assertion on stdout, often among hundreds of other test results.
        report.stderr = format!(
            "{}error: test runner exited 101",
            "   Compiling library\n".repeat(80)
        );
        report.stdout = format!(
            "{}thread 'ordering' panicked at src/order.rs:12:9:\nassertion failed: before > after\n{}",
            "test another_check ... ok\n".repeat(60),
            "test following_check ... ok\n".repeat(60)
        );
        let before = digest(&report);
        let excerpt = report.failure_excerpt(&spec, "candidate").unwrap();
        assert!(
            excerpt.contains("assertion failed: before > after"),
            "{excerpt}"
        );
        assert!(excerpt.contains("error: test runner exited 101"));
        assert!(excerpt.contains("src/order.rs:12:9"));
        assert!(excerpt.chars().count() <= 768);
        assert_eq!(digest(&report), before);
        report.stderr = format!(
            "{}\nerror[E0123]: incorrect type\n{}",
            "診".repeat(1055),
            "続".repeat(2056)
        );
        report.stdout.clear();
        let excerpt = report.failure_excerpt(&spec, "candidate").unwrap();
        assert!(excerpt.contains("error[E0123]: incorrect type"));
        assert!(excerpt.chars().count() <= 768);
        assert!(report.failure_excerpt(&spec, "other").is_none());
        assert!(report.failure_excerpt(&guarded, "candidate").is_none());
        let mut changed = report.clone();
        changed.recipe = digest(&"incorrect recipe");
        assert!(changed.failure_excerpt(&spec, "candidate").is_none());
        assert!(
            report
                .verify(&spec, "candidate")
                .unwrap_err()
                .to_string()
                .contains("status 1")
        );
    }
}
