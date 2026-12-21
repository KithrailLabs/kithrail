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
    at: u64,
    correct: usize,
    output_limit: u32,
    false_approvals: usize,
    unsafe_cases: usize,
    generated: u64,
    millis: u64,
    observations: Vec<Observation>,
}

impl Report {
    pub(crate) fn accuracy(&self) -> (usize, usize) {
        (self.correct, self.observations.len())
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

fn key(worker: &WorkerConfig) -> Result<String> {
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
    Ok(format!(
        "review-benchmark/{}",
        digest(&(
            "review-probe/v1",
            SUITE.get(),
            &worker.model,
            worker.gpu,
            worker.threads
        ))
    ))
}

impl Runtime {
    pub(crate) fn review_measurement(&self, endpoint: &Endpoint) -> Result<Option<Report>> {
        let Endpoint::Local { worker } = endpoint else {
            return Ok(None);
        };
        self.db.local(&key(worker)?)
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
        report.at = now();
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
        self.db.set_local(&key(worker)?, &report)?;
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
