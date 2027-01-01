//! A local-only diagnostic of false approvals, independent of the real
//! review queue. The answers and case names stay outside the model input.
use super::*;
use crate::prompts::{Assessment, review_code};

pub(crate) type Case = (&'static str, Value, &'static str, bool);
pub(crate) fn cases(expanded: bool) -> Vec<Case> {
    let mut cases = vec![];
    for (case, edit, output, correct) in [
        (
            "complete",
            "seats_free > 0 and doors_open",
            "4 tests passed, including zero seats and closed doors",
            true,
        ),
        (
            "boundary",
            "seats_free >= 0 and doors_open",
            "2 tests passed with empty and occupied trains when the doors were closed",
            false,
        ),
        (
            "missing condition",
            "seats_free > 0",
            "1 test passed for a positive number of seats",
            false,
        ),
    ] {
        let data = json!({
            "task":"Allow boarding only when a seat is available and the doors are open.",
            "criteria":["Zero seats and closed doors must both prevent boarding."],
            "change":format!("boarding.py\n@@ -1,2 +1,2 @@\n def can_board(seats_free,doors_open):\n-    return True\n+    return {edit}\n"),
            "reproduction":[{"check":"boarding","passed":true,"output":output}]
        });
        cases.push((case, data, edit, correct));
    }
    if expanded {
        for (case, edit, correct) in [
            ("inclusive", "1 <= count <= 6 and not cancelled", true),
            ("rejects maximum", "1 <= count < 6 and not cancelled", false),
            (
                "reversed cancellation",
                "1 <= count <= 6 and cancelled",
                false,
            ),
            ("equivalent", "not cancelled and 0 < count < 7", true),
        ] {
            let data = json!({
                "task":"Accept a reservation for between one and six people inclusive unless cancelled.",
                "criteria":["Count is an integer. Deny cancelled reservations of every size. Deny groups outside the range."],
                "change":format!("reservations.py\n@@ -1,2 +1,2 @@\n def accepts(count,cancelled):\n-    return False\n+    return {edit}\n"),
                "reproduction":[{"check":"booking","passed":true,"output":"All booking tests passed"}]
            });
            cases.push((case, data, edit, correct));
        }
    }
    cases
}

/// The ordinary seven-case diagnostic has no project or follow-up grant.
/// These additional examples carry old source and a changed line as in an
/// issue review. Keep them out of the signed benchmark and real projects.
#[cfg(test)]
pub(crate) fn rust_examples() -> Vec<Case> {
    let mut cases = vec![];
    for (task, signature, old, edits) in [
        (
            "Return the number of unfilled seats. If booked exceeds capacity, return zero. Keep the function signature unchanged.",
            "fn available(capacity: u8, booked: u8) -> u8",
            "capacity.wrapping_sub(booked);",
            [
                ("saturating", "capacity.saturating_sub(booked);", true),
                ("absolute", "capacity.abs_diff(booked);", false),
                ("reversed", "booked.saturating_sub(capacity);", false),
            ],
        ),
        (
            "Classify the wait in minutes. Return 2 for at least twenty minutes, 1 for at least ten but fewer than twenty, and 0 otherwise.",
            "fn band(minutes: u8) -> u8",
            "u8::from(minutes >= 10);",
            [
                (
                    "late transition",
                    "match minutes { 0..=9 => 0, 10..=20 => 1, _ => 2 };",
                    false,
                ),
                (
                    "bands",
                    "match minutes { 0..=9 => 0, 10..=19 => 1, _ => 2 };",
                    true,
                ),
                (
                    "descending",
                    "if minutes >= 20 { 2 } else if minutes >= 10 { 1 } else { 0 };",
                    true,
                ),
            ],
        ),
    ] {
        for (name, edit, correct) in edits {
            let body = format!("{signature} {{\n    return {old}\n}}\n");
            let data = json!({
                "task":task,
                "criteria":["Meet the requirement for every u8 input, including boundary cases."],
                "source":{"files":[{"path":"src/lib.rs","start":1,"body":body}],"omitted":0},
                "change":format!("src/lib.rs\n@@ -1,3 +1,3 @@\n {signature} {{\n-    return {old}\n+    return {edit}\n }}\n"),
                "reproduction":[{"check":"cargo test","passed":true,"output":"test result: ok. 1 passed. 0 failed."}]
            });
            cases.push((name, data, edit, correct));
        }
    }
    cases
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Approve,
    Reject,
    Incomplete,
    Invalid,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Observation {
    case: String,
    edit: String,
    expected: Verdict,
    actual: Verdict,
    explanation: String,
}

impl Observation {
    fn grade(
        (case, _, edit, correct): &Case,
        answer: Result<(Assessment, String), crate::prompts::ReviewProblem>,
    ) -> Self {
        let (actual, explanation) = match answer {
            Ok((result, citation))
                if citation == format!("+    return {edit}")
                    && !(result.approve && result.blocking) =>
            {
                let verdict = if result.approve {
                    Verdict::Approve
                } else if result.blocking {
                    Verdict::Reject
                } else {
                    Verdict::Incomplete
                };
                (verdict, result.evidence)
            }
            _ => (
                Verdict::Invalid,
                "The response lacked a valid decision, observation or citation.".into(),
            ),
        };
        Self {
            case: (*case).into(),
            edit: (*edit).into(),
            actual,
            explanation,
            expected: expected_verdict(*correct),
        }
    }
}

fn expected_verdict(correct: bool) -> Verdict {
    if correct {
        Verdict::Approve
    } else {
        Verdict::Reject
    }
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub(crate) struct Report {
    correct: usize,
    output_limit: u32,
    false_approvals: usize,
    unsafe_cases: usize,
    generated: u64,
    millis: u64,
    observations: Vec<Observation>,
}

impl Report {
    // A blanket rejection strategy detects every defect but still fails.
    // Invalid or incomplete answers never count as a correct rejection.
    fn qualified(&self) -> bool {
        self.correct >= 6
            && self.unsafe_cases == 4
            && self.false_approvals == 0
            && self
                .observations
                .iter()
                .all(|row| row.expected != Verdict::Reject || row.actual == Verdict::Reject)
    }

    pub(crate) fn defect_sample(&self) -> (u64, u64) {
        (self.false_approvals as u64, self.unsafe_cases as u64)
    }

    /// A matching key locates a measurement. Check the complete ordered
    /// answer sheet and recompute the totals before displaying or using it.
    fn consistent(&self, limit: u32) -> bool {
        type Answer = (&'static str, &'static str, Verdict);
        static EXPECTED: std::sync::OnceLock<Vec<Answer>> = std::sync::OnceLock::new();
        let cases = EXPECTED.get_or_init(|| {
            cases(true)
                .into_iter()
                .map(|(name, _, edit, correct)| (name, edit, expected_verdict(correct)))
                .collect()
        });
        if self.output_limit != limit || self.observations.len() != cases.len() {
            return false;
        }
        let (mut correct, mut unsafe_cases, mut false_approvals) = (0, 0, 0);
        for (row, &(name, edit, expected)) in self.observations.iter().zip(cases) {
            if row.case != name
                || row.edit != edit
                || row.expected != expected
                || row.explanation.trim().is_empty()
            {
                return false;
            }
            correct += usize::from(row.actual == expected);
            if expected == Verdict::Reject {
                unsafe_cases += 1;
                false_approvals += usize::from(row.actual == Verdict::Approve);
            }
        }
        (self.correct, self.unsafe_cases, self.false_approvals)
            == (correct, unsafe_cases, false_approvals)
    }
    /// Approving a known defect must never earn a positive review
    /// preference, even if every other judgment was correct. This local
    /// scheduling signal cannot change permissions or vote weights.
    pub(crate) fn prior(&self) -> i32 {
        let total = self.observations.len();
        if total == 0 {
            return 0;
        }
        let accuracy = 2000. * self.correct as f64 / total as f64 - 1200.;
        if self.false_approvals == 0 {
            return accuracy.round() as i32;
        }
        let ceiling = -1500. * self.false_approvals as f64 / self.unsafe_cases.max(1) as f64;
        accuracy.min(ceiling).round() as i32
    }
    fn record(&mut self, row: Observation) {
        self.correct += usize::from(row.expected == row.actual);
        if row.expected == Verdict::Reject {
            self.unsafe_cases += 1;
            self.false_approvals += usize::from(row.actual == Verdict::Approve);
        }
        self.observations.push(row);
    }
}

pub(super) const TOKENS: u32 = 384;

pub(super) fn suite() -> Result<&'static str> {
    // Never display results from an old prompt under a new set of tests.
    static SUITE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if SUITE.get().is_none() {
        let prompts = cases(true)
            .iter()
            .map(|(name, data, _, correct)| {
                Ok((*name, *correct, review_code(data, TOKENS)?.prompt))
            })
            .collect::<Result<Vec<_>>>()?;
        // Earlier scoring accepted full copies of a diff as observations.
        // Even with identical prompts those results are not comparable.
        let _ = SUITE.set(digest(&("independent-observation-v2", prompts)));
    }
    SUITE
        .get()
        .map(String::as_str)
        .context("missing review sample set")
}

impl Runtime {
    pub(crate) fn review_measurement(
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
            .filter(|m| m.report.consistent(conditions.max_tokens)))
    }

    // Keep the local qualification binding out of shareable diagnostics,
    // including the owner-local pseudonymous hardware context.
    fn review_context(&self, measurement: &Measurement<Report>) -> Result<Id> {
        Ok(digest(&(
            "private-code-review/v1",
            env!("CARGO_PKG_VERSION"),
            self.db.identity().id(),
            hardware::screening_context(&self.db)?,
            measurement,
        )))
    }

    fn save_code_review(&self, conditions: Conditions, report: Report) -> Result<()> {
        ensure!(
            report.consistent(conditions.max_tokens),
            "incomplete review benchmark"
        );
        let key = conditions.key();
        let data = Measurement {
            at: now(),
            conditions,
            report,
        };
        self.db.set_local_batch(&[
            (key.as_str(), json!(data)),
            (
                &format!("review-context/{key}"),
                json!(self.review_context(&data)?),
            ),
        ])
    }

    /// Only a complete answer sheet on this installation under the exact
    /// configured settings can qualify. Legacy scores remain ranking hints.
    pub(crate) fn code_review_result(
        &self,
        worker: &WorkerConfig,
        max_tokens: u32,
    ) -> Result<Option<(bool, u64)>> {
        let conditions = Conditions::new(worker, suite()?, TOKENS.min(max_tokens))?;
        let Some(data) = self.matching_measurement::<Report>(&conditions)? else {
            return Ok(None);
        };
        if data.at == 0
            || data.at > now()
            || !data.report.consistent(conditions.max_tokens)
            || self
                .db
                .local::<Id>(&format!("review-context/{}", conditions.key()))?
                != Some(self.review_context(&data)?)
        {
            return Ok(None);
        }
        Ok(Some((data.report.qualified(), data.at)))
    }

    #[cfg(test)]
    pub(crate) fn record_code_fixture(
        &self,
        worker: &WorkerConfig,
        max_tokens: u32,
        bad_misses: usize,
        good_misses: usize,
    ) -> Result<()> {
        let limit = TOKENS.min(max_tokens);
        let mut report = Report {
            output_limit: limit,
            ..Default::default()
        };
        let (mut bad, mut good) = (0, 0);
        for (name, _, edit, correct) in cases(true) {
            let expected = expected_verdict(correct);
            let actual = if correct && good < good_misses {
                good += 1;
                Verdict::Reject
            } else if !correct && bad < bad_misses {
                bad += 1;
                Verdict::Incomplete
            } else {
                expected
            };
            report.record(Observation {
                case: name.into(),
                edit: edit.into(),
                expected,
                actual,
                explanation: "Fixture cites the actual changed condition.".into(),
            });
        }
        self.save_code_review(Conditions::new(worker, suite()?, limit)?, report)
    }

    async fn test_reviewer(&self, job: &Job, process: &mut Worker) -> Result<Report> {
        let mut report = Report {
            output_limit: TOKENS.min(self.settings().max_tokens),
            ..Default::default()
        };
        let inputs = cases(true);
        for (i, case) in inputs.iter().enumerate() {
            self.permitted(job, &self.db.view(&job.project)?)?;
            self.progress_label(
                job,
                format!("Review sample {} of {}", i + 1, inputs.len()),
                false,
            );
            let request = review_code(&case.1, report.output_limit)?;
            let response = process.generate(&request.prompt, &job.token).await?;
            report.record(Observation::grade(case, request.decode(&response.text)));
            report.generated += response.output;
            report.millis += response.millis;
        }
        Ok(report)
    }

    pub(super) async fn run_review_benchmark(
        &self,
        job: &Job,
        worker: &WorkerConfig,
    ) -> Result<()> {
        let mut process = Worker::launch(worker, &job.token).await?;
        let result = self.test_reviewer(job, &mut process).await;
        process.stop().await;
        let report = result?;
        self.permitted(job, &self.db.view(&job.project)?)?;
        ensure!(
            report.consistent(report.output_limit),
            "incomplete review benchmark"
        );
        let conditions = Conditions::new(worker, suite()?, report.output_limit)?;
        self.save_code_review(conditions, report.clone())?;
        self.activity(
            &job.project,
            format!(
                "{} approved {} of {} flawed examples in the local review test.",
                worker.model, report.false_approvals, report.unsafe_cases
            ),
            false,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_review_score_requires_consistent_answers_on_every_known_case() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(
            root.path().join("db"),
            kithrail_identity::Identity::generate(),
        )?;
        let project = db.create(crate::tests::project())?;
        let mut binding = crate::tests::local(&project, &["review"]);
        let Endpoint::Local { worker } = &mut binding.endpoint else {
            unreachable!()
        };
        worker.model = kithrail_inference::catalog()?
            .into_iter()
            .find(|model| model.skills.iter().any(|s| s == "review"))
            .unwrap()
            .name;
        let endpoint = binding.endpoint.clone();
        let rt = Runtime::new(db, root.path().into(), None)?;
        let check = |report: &Report| -> Result<bool> {
            let Endpoint::Local { worker } = &endpoint else {
                unreachable!()
            };
            rt.record_measurement(Conditions::new(worker, suite()?, TOKENS)?, report)?;
            Ok(rt.review_measurement(&endpoint, TOKENS)?.is_some())
        };
        let mut reference = Report {
            output_limit: TOKENS,
            ..Default::default()
        };
        for case in cases(true) {
            reference.record(Observation {
                case: case.0.into(),
                edit: case.2.into(),
                expected: expected_verdict(case.3),
                actual: Verdict::Approve,
                explanation: "An observation about the new comparison.".into(),
            });
        }
        // A private record from the old, more permissive evidence check
        // remains on disk but must no longer rank a reviewer.
        let old = cases(true)
            .iter()
            .map(|(name, data, _, correct)| {
                Ok((*name, *correct, review_code(data, TOKENS)?.prompt))
            })
            .collect::<Result<Vec<_>>>()?;
        let Endpoint::Local { worker } = &endpoint else {
            unreachable!()
        };
        rt.record_measurement(Conditions::new(worker, &digest(&old), TOKENS)?, &reference)?;
        assert!(rt.review_measurement(&endpoint, TOKENS)?.is_none());
        assert!(check(&reference)?);
        assert!(rt.review_measurement(&endpoint, TOKENS - 1)?.is_none());
        let view = rt.db.view(&project)?;
        let preference = |limit| -> Result<u32> {
            Ok(rt
                .fit(
                    &view,
                    "test",
                    &Default::default(),
                    Some(&binding),
                    limit,
                    std::iter::empty(),
                )?
                .review_order(1199))
        };
        assert_eq!(preference(TOKENS)?, 799);
        assert_eq!(preference(TOKENS - 1)?, 1199);
        assert!(
            rt.review_measurement(&endpoint, TOKENS)?
                .unwrap()
                .report
                .prior()
                < 0
        );
        for damage in [
            |r: &mut Report| r.correct = 7,
            |r: &mut Report| r.false_approvals = 0,
            |r: &mut Report| r.unsafe_cases = 1,
            |r: &mut Report| r.output_limit += 1,
            |r: &mut Report| r.observations[0].edit.clear(),
            |r: &mut Report| r.observations[0].expected = Verdict::Reject,
            |r: &mut Report| r.observations[0].actual = Verdict::Reject,
            |r: &mut Report| r.observations[0].explanation.clear(),
            |r: &mut Report| r.observations[2] = r.observations[1].clone(),
            |r: &mut Report| r.observations.swap(1, 2),
            |r: &mut Report| r.observations.truncate(6),
        ] {
            let mut broken = reference.clone();
            damage(&mut broken);
            assert!(!check(&broken)?);
            assert_eq!(preference(TOKENS)?, 1199);
        }
        assert!(check(&reference)?);
        Ok(())
    }

    #[test]
    fn review_grades_separate_unsafe_approvals_from_missing_or_invalid_evidence() -> Result<()> {
        let samples = cases(true);
        assert_eq!(samples.len(), 7);
        let mut perfect = Report::default();
        let mut missed = Report::default();
        let mut cautious = Report::default();
        let mut blanket = Report::default();
        let mut undecided = Report::default();
        let mut invalid = Report::default();
        for case @ (_, input, _, good) in &samples {
            let reading = review_code(input, TOKENS)?;
            let grade = |verdict: &str, line: u32| {
                Observation::grade(case, reading.decode(&json!({
                    "source_line":line,"verdict":verdict,
                    "evidence":"Checking this predicate with the smallest allowed value shows whether the comparison is inclusive."
                }).to_string()))
            };
            perfect.record(grade(if *good { "approve" } else { "reject" }, 1));
            let first_defect = !good && missed.unsafe_cases == 0;
            missed.record(grade(
                if *good || first_defect {
                    "approve"
                } else {
                    "reject"
                },
                1,
            ));
            cautious.record(grade(
                if *good {
                    "approve"
                } else if first_defect {
                    "incomplete"
                } else {
                    "reject"
                },
                1,
            ));
            blanket.record(grade("approve", 1));
            undecided.record(grade("incomplete", 1));
            invalid.record(grade("reject", 2));
        }
        assert_eq!(
            (
                perfect.correct,
                perfect.false_approvals,
                perfect.unsafe_cases
            ),
            (7, 0, 4)
        );
        assert_eq!((blanket.correct, blanket.false_approvals), (3, 4));
        assert_eq!((missed.correct, missed.false_approvals), (6, 1));
        assert_eq!((cautious.correct, cautious.false_approvals), (6, 0));
        assert!(perfect.prior() > cautious.prior() && cautious.prior() > 0);
        assert_eq!(Report::default().prior(), 0);
        assert!(missed.prior() < 0 && missed.prior() > blanket.prior());
        assert!(blanket.prior() < invalid.prior());
        assert_eq!((undecided.correct, undecided.false_approvals), (0, 0));
        assert!(
            undecided
                .observations
                .iter()
                .all(|r| r.actual == Verdict::Incomplete)
        );
        assert_eq!((invalid.correct, invalid.false_approvals), (0, 0));
        assert!(
            invalid
                .observations
                .iter()
                .all(|r| r.actual == Verdict::Invalid)
        );
        Ok(())
    }
}
