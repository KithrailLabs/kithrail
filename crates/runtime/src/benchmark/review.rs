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

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Approve,
    Reject,
    Incomplete,
    Invalid,
}

#[derive(Serialize, Deserialize, Debug)]
struct Observation {
    case: String,
    edit: String,
    expected: Verdict,
    actual: Verdict,
    explanation: String,
}

impl Observation {
    fn grade((case, _, edit, correct): &Case, answer: Result<(Assessment, String)>) -> Self {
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
            expected: if *correct {
                Verdict::Approve
            } else {
                Verdict::Reject
            },
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Default)]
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

const TOKENS: u32 = 384;

fn suite() -> Result<&'static str> {
    // Never display results from an old prompt under a new set of tests.
    static SUITE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if SUITE.get().is_none() {
        let prompts = cases(true)
            .iter()
            .map(|(name, data, _, correct)| {
                Ok((*name, *correct, review_code(data, TOKENS)?.prompt))
            })
            .collect::<Result<Vec<_>>>()?;
        let _ = SUITE.set(digest(&prompts));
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
        self.matching_measurement(&conditions)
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
        let conditions = Conditions::new(worker, suite()?, report.output_limit)?;
        self.record_measurement(conditions, &report)?;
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
