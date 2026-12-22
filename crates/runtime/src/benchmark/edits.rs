//! Six local Rust edit samples. No project data, tools, votes, or execution
//! of generated code. Compare the entire reconstructed source byte for byte.
use super::*;
use crate::prompts::{Replacement, replace_file};
use kithrail_inference::{Completion, Prompt};
use kithrail_project::EditWindow;
use kithrail_scheduler::EditScores;

pub(super) const TOKENS: u32 = 512;

const PATH: &str = "demo/src/policy.rs";
const LIMIT: usize = 768;

struct Case {
    name: &'static str,
    request: &'static str,
    source: &'static str,
    recovery: Option<(&'static str, &'static str)>,
    expected: &'static str,
}

fn examples() -> [Case; 6] {
    [
        Case {
            name: "admit",
            request: "Open admission at 18 including that exact age. Change only the comparison operator.",
            source: "fn admit(age: u8) -> bool {\n    age > 18\n}\n",
            recovery: None,
            expected: "fn admit(age: u8) -> bool {\n    age >= 18\n}\n",
        },
        Case {
            name: "fare",
            request: "Four rides cost 28 units. Change only the multiplier for the flat per-ride fee.",
            source: "fn fare(rides: u32) -> u32 {\n    rides.saturating_mul(9)\n}\n",
            recovery: None,
            expected: "fn fare(rides: u32) -> u32 {\n    rides.saturating_mul(7)\n}\n",
        },
        Case {
            name: "width",
            request: "The integer width for Medium must be strictly between Small and Large. Change only the Medium literal.",
            source: "fn width(size: Size) -> u8 {\n    match size {\n        Size::Small => 8,\n        Size::Medium => 8,\n        Size::Large => 10,\n    }\n}\n",
            recovery: None,
            expected: "fn width(size: Size) -> u8 {\n    match size {\n        Size::Small => 8,\n        Size::Medium => 9,\n        Size::Large => 10,\n    }\n}\n",
        },
        Case {
            name: "reserve",
            request: "Reject reservations when no seats are free or the service is closed. Keep the existing conditions and change only the boolean operator.",
            source: "fn reserve(free: u32, open: bool) -> bool {\n    free > 0 || open\n}\n",
            recovery: Some((
                "fn reserve(free: u32, open: bool) -> bool {\n    free >= 0 && open\n}\n",
                "assertion failed: !reserve(0, true)",
            )),
            expected: "fn reserve(free: u32, open: bool) -> bool {\n    free > 0 && open\n}\n",
        },
        Case {
            name: "retry",
            request: "Use a maximum delay of 16 seconds. Keep the minimum and the clamping method unchanged.",
            source: "fn retry(seconds: u16) -> u16 {\n    seconds.clamp(2, 10)\n}\n",
            recovery: Some((
                "fn retry(seconds: u16) -> u16 {\n    seconds.clamp(4, 16)\n}\n",
                "retry(1) returned 4, expected 2",
            )),
            expected: "fn retry(seconds: u16) -> u16 {\n    seconds.clamp(2, 16)\n}\n",
        },
        Case {
            name: "fare_class",
            request: "A child ticket must cost exactly half a standard ticket. Only the child amount may change.",
            source: "fn fare_class(child: bool) -> u8 {\n    if child { 4 } else { 14 }\n}\n",
            recovery: Some((
                "fn fare_class(child: bool) -> u8 {\n    if child { 4 } else { 8 }\n}\n",
                "standard ticket price changed unexpectedly",
            )),
            expected: "fn fare_class(child: bool) -> u8 {\n    if child { 7 } else { 14 }\n}\n",
        },
    ]
}

struct Sample {
    window: EditWindow,
    prompt: Prompt,
    expected: String,
    original: String,
}

impl Case {
    fn sample(&self, limit: u32) -> Result<Sample> {
        let title = format!("Fix the {} function in {PATH}.", self.name);
        let spec = ProjectSpec::observe("Local test", "Use synthetic input only.");
        let mut data = json!({"objective":format!("{title}\n{}",self.request),
            "task":{"title":title,"criteria":["Make the minimum requested edit. Preserve all other text exactly."]},
            "untrusted_origin":{"kind":"github"}});
        let current = match self.recovery {
            Some((draft, failure)) => {
                data["rejected_draft"] = json!(true);
                data["previous_findings"] = json!([failure]);
                draft
            }
            None => self.source,
        };
        let file = |body: &str| format!("{}{}", "// sibling contents\n".repeat(64), body);
        let pinned = file(self.source);
        let original = file(current);
        let window = EditWindow::select(PATH, &title, original.clone(), LIMIT)
            .context("missing synthetic function")?;
        let baseline = window.pinned_function(PATH, &title, &pinned, LIMIT);
        ensure!(
            window.function() == Some(self.name) && baseline.is_some() == self.recovery.is_some(),
            "unexpected edit benchmark window"
        );
        let prompt = replace_file(&data, &spec, PATH, &window, baseline, limit, 4096);
        Ok(Sample {
            window,
            prompt,
            original,
            expected: file(self.expected),
        })
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Exact,
    Unchanged,
    Different,
    Invalid,
}

impl Sample {
    fn grade(&self, reply: &str) -> Verdict {
        let applied = serde_json::from_str::<Replacement>(reply)
            .ok()
            .and_then(|edit| self.window.apply(edit.content).ok());
        match applied {
            Some(s) if s == self.expected => Verdict::Exact,
            Some(s) if s == self.original => Verdict::Unchanged,
            Some(_) => Verdict::Different,
            None => Verdict::Invalid,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Observation {
    case: String,
    correction: bool,
    verdict: Verdict,
}

#[derive(Serialize, Deserialize, Default)]
pub(crate) struct Report {
    observations: Vec<Observation>,
    generated: u64,
    millis: u64,
    peak_mib: u64,
}

impl Report {
    fn record(&mut self, case: &Case, sample: &Sample, result: &Completion) {
        self.observations.push(Observation {
            case: case.name.into(),
            correction: case.recovery.is_some(),
            verdict: sample.grade(&result.text),
        });
        self.generated = self.generated.saturating_add(result.output);
        self.millis = self.millis.saturating_add(result.millis);
        self.peak_mib = self.peak_mib.max(result.peak_mib);
    }

    pub(crate) fn scores(&self) -> Option<EditScores> {
        let cases = examples();
        if self.observations.len() != cases.len() {
            return None;
        }
        let mut scores = EditScores::default();
        for (row, expected) in self.observations.iter().zip(cases) {
            if row.case != expected.name || row.correction != expected.recovery.is_some() {
                return None;
            }
            if row.verdict == Verdict::Exact {
                if row.correction {
                    scores.correction += 1
                } else {
                    scores.first += 1
                }
            }
        }
        Some(scores)
    }
}

pub(super) fn suite() -> Result<&'static str> {
    static SUITE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if SUITE.get().is_none() {
        let material = examples()
            .iter()
            .map(|case| {
                let sample = case.sample(TOKENS)?;
                Ok((
                    case.name,
                    case.recovery.is_some(),
                    sample.prompt,
                    sample.original,
                    sample.expected,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let _ = SUITE.set(digest(&("rust-edits-v1", material)));
    }
    SUITE
        .get()
        .map(String::as_str)
        .context("missing edit samples")
}

impl Runtime {
    pub(crate) fn edit_measurement(
        &self,
        endpoint: &Endpoint,
        max_tokens: u32,
    ) -> Result<Option<Measurement<Report>>> {
        let Endpoint::Local { worker } = endpoint else {
            return Ok(None);
        };
        let Ok(conditions) = Conditions::new(worker, suite()?, TOKENS.min(max_tokens)) else {
            return Ok(None);
        };
        Ok(self
            .matching_measurement::<Report>(&conditions)?
            .filter(|m| m.report.scores().is_some()))
    }

    async fn test_editor(&self, job: &Job, worker: &mut Worker, limit: u32) -> Result<Report> {
        let mut report = Report::default();
        let cases = examples();
        for (index, case) in cases.iter().enumerate() {
            self.permitted(job, &self.db.view(&job.project)?)?;
            self.progress_label(
                job,
                format!("Rust edit {} of {}", index + 1, cases.len()),
                false,
            );
            let sample = case.sample(limit)?;
            let result = worker.generate(&sample.prompt, &job.token).await?;
            report.record(case, &sample, &result);
        }
        Ok(report)
    }

    pub(super) async fn run_edit_benchmark(&self, job: &Job, config: &WorkerConfig) -> Result<()> {
        let limit = TOKENS.min(self.settings().max_tokens);
        let conditions = Conditions::new(config, suite()?, limit)?;
        let mut worker = Worker::launch(config, &job.token).await?;
        let result = self.test_editor(job, &mut worker, limit).await;
        worker.stop().await;
        let report = result?;
        let scores = report.scores().context("incomplete edit results")?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        ensure!(!job.token.is_cancelled(), "edit test interrupted");
        self.record_measurement(conditions, report)?;
        self.activity(
            &job.project,
            format!(
                "{} matched {} of 3 first edits and {} of 3 corrections.",
                config.model, scores.first, scores.correction
            ),
            false,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(content: &str) -> String {
        json!({"content":content,"summary":"Synthetic response with a private marker."}).to_string()
    }

    #[test]
    fn bids_require_a_complete_matching_private_edit_measurement() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(
            root.path().join("db"),
            kithrail_identity::Identity::generate(),
        )?;
        let project = db.create(crate::tests::project())?;
        let mut view = db.view(&project)?;
        let mut binding = crate::tests::local(&project, &["implement"]);
        let model = kithrail_inference::catalog()?
            .into_iter()
            .find(|m| m.skills.iter().any(|s| s == "implement"))
            .unwrap();
        binding.model = model.name.clone();
        binding.family = model.family;
        let Endpoint::Local { worker } = &mut binding.endpoint else {
            unreachable!()
        };
        worker.model = model.name;
        let conditions = Conditions::new(worker, suite()?, TOKENS)?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let profile = |view: &View, binding: &kithrail_providers::Binding, limit: u32| {
            rt.fit(
                view,
                "local",
                &Default::default(),
                Some(binding),
                limit,
                std::iter::empty(),
            )
        };
        let before = db.record_ids(&project)?;
        let mut report = Report::default();
        for case in examples() {
            report.observations.push(Observation {
                case: case.name.into(),
                correction: case.recovery.is_some(),
                verdict: if case.recovery.is_some() {
                    Verdict::Different
                } else {
                    Verdict::Exact
                },
            });
        }
        rt.record_measurement(conditions, &report)?;
        assert!(profile(&view, &binding, TOKENS)?.edits.is_none());
        view.spec = kithrail_project::example()?.0;
        let measured = profile(&view, &binding, TOKENS)?;
        assert_eq!(
            measured.edits,
            Some(EditScores {
                first: 3,
                correction: 0
            })
        );
        assert!(profile(&view, &binding, TOKENS - 1)?.edits.is_none());
        let Endpoint::Local { worker } = &mut binding.endpoint else {
            unreachable!()
        };
        worker.threads += 1;
        assert!(profile(&view, &binding, TOKENS)?.edits.is_none());
        let Endpoint::Local { worker } = &mut binding.endpoint else {
            unreachable!()
        };
        worker.threads -= 1;
        report.observations.pop();
        rt.record_measurement(Conditions::new(worker, suite()?, TOKENS)?, &report)?;
        assert!(profile(&view, &binding, TOKENS)?.edits.is_none());
        assert_eq!(before, db.record_ids(&project)?);
        Ok(())
    }

    #[test]
    fn each_case_checks_the_whole_file_without_recording_model_output() -> Result<()> {
        let mut report = Report::default();
        for (index, case) in examples().iter().enumerate() {
            let sample = case.sample(280)?;
            assert_eq!(sample.prompt.max_tokens, 280);
            assert!(!sample.prompt.prompt.contains("sibling contents"));
            assert!(sample.prompt.prompt.contains(case.request));
            assert!(
                !sample
                    .prompt
                    .prompt
                    .contains(&json!(case.expected).to_string())
            );
            assert_eq!(
                sample.prompt.prompt.contains("Staged draft"),
                case.recovery.is_some()
            );
            assert_eq!(sample.grade(&answer(case.expected)), Verdict::Exact);
            assert_eq!(
                sample.grade(&answer(sample.window.original())),
                Verdict::Unchanged
            );
            let changed = case.expected.replacen("    ", "      ", 1);
            assert_eq!(sample.grade(&answer(&changed)), Verdict::Different);
            for bad in [
                "{}".to_owned(),
                answer("fn another() {}\n"),
                answer(&format!("{}fn injected() {{}}\n", case.expected)),
            ] {
                assert_eq!(sample.grade(&bad), Verdict::Invalid);
            }
            assert!(report.scores().is_none());
            report.record(
                case,
                &sample,
                &Completion {
                    text: if index % 2 == 0 {
                        answer(case.expected)
                    } else {
                        answer(sample.window.original())
                    },
                    input: 40,
                    output: 25,
                    millis: 94,
                    peak_mib: 1800 + index as u64,
                },
            );
        }
        assert_eq!(
            report.scores(),
            Some(EditScores {
                first: 2,
                correction: 1
            })
        );
        assert_eq!(
            (report.generated, report.millis, report.peak_mib),
            (150, 564, 1805)
        );
        let stored = serde_json::to_string(&report)?;
        assert!(
            !stored.contains("private marker") && !stored.contains("fn ") && !stored.contains(PATH)
        );
        report.observations.swap(0, 1);
        assert!(report.scores().is_none());
        report.observations.swap(0, 1);
        report.observations[4].correction = false;
        assert!(report.scores().is_none());
        assert!(valid_hash(suite()?));
        assert_ne!(suite()?, Benchmark::suite());
        Ok(())
    }
}
