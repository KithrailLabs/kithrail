//! Per-project observations inform scheduling, never permission checks.
use super::*;
use kithrail_providers::Binding;
use kithrail_scheduler::{Experience, Fit};
use kithrail_store::ModelUsage;

#[derive(Default, Serialize, Deserialize)]
struct Count {
    valid: u64,
    invalid: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Checks {
    classify: Count,
    plan: Count,
    assist: Count,
    discover: Count,
}

fn key(project: &str, agent: &str) -> String {
    format!(
        "matching/{}",
        digest(&("validated-work/v1", project, agent))
    )
}

#[derive(Clone, Copy)]
pub(super) enum Check {
    Classify,
    Plan,
    Assist,
    Discover,
}

pub(super) fn simple(view: &View, objective: &Objective) -> bool {
    // Reports with logs or reproduction steps need a full plan.
    let title = view.issue_title(objective).unwrap_or(&objective.title);
    title == objective.title && prompts::prefer_splitter(title, &view.spec)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Planning {
    Model(u32),
    Classify,
    Rules,
}

impl Planning {
    /// Reserve space for the instructions and the complete request before
    /// ranking a planner. A short local context may still fit classification.
    /// Use only the capabilities granted for this project.
    pub(super) fn route(agent: &Agent, simple: bool, title: &str, limit: u32) -> Self {
        let max = limit.min(3072);
        let fits = |output: u32| title.len() + 1024 + output as usize <= agent.context as usize;
        let classifier = agent.provider == "local" && agent.capabilities.contains("classify");
        if agent.capabilities.contains("plan") && !(simple && classifier) && fits(max) {
            Self::Model(max)
        } else if classifier && fits(120) {
            Self::Classify
        } else {
            Self::Rules
        }
    }

    pub(super) fn preferred(self, simple: bool) -> bool {
        matches!(self, Self::Model(_)) || (simple && self == Self::Classify)
    }

    /// The exact tokenizer belongs to the worker. Budget conservatively in
    /// UTF-8 bytes for the assembled prompt, schema and chat framing. This
    /// check runs before generation can reserve an account allowance.
    pub(super) fn fits(prompt: &Prompt, context: u32) -> bool {
        prompt.system.len()
            + prompt.prompt.len()
            + prompt.schema.as_ref().map_or(0, |s| s.to_string().len())
            + 128
            + prompt.max_tokens as usize
            <= context as usize
    }
}

pub(super) fn seed(fit: &mut Fit, model: &kithrail_inference::Model, documents: bool) {
    // Start from the signed catalog, including imported weights. Small
    // classifiers are inexpensive for simple requests. Nobody is excluded.
    let has = |name| model.skills.iter().any(|s| s == name);
    let hint = |s| if has(s) { 550 } else { -250 };
    fit.classify
        .prior(hint("classify") + if model.ram_mib <= 2048 { 350 } else { 0 });
    fit.plan.prior(hint("plan"));
    fit.implement.prior(if documents {
        hint("draft")
    } else {
        hint("implement") + if has("code") { 300 } else { 0 }
    });
    fit.review.prior(hint("review"));
    fit.assist.prior(hint("assist"));
    fit.discover.prior(hint("discover"));
}

impl Runtime {
    /// Dispatch serializes work for one agent. Save only aggregate counts
    /// on the originating device. Never replay an accepted operation just
    /// because optional performance telemetry could not be persisted.
    pub(super) fn record_check(&self, job: &workflow::Job, kind: Check, valid: bool) {
        let Some(id) = job.agent.as_deref() else {
            return;
        };
        if job.token.is_cancelled() {
            return;
        }
        let key = key(&job.project, id);
        let Ok(previous) = self.db.local::<Checks>(&key) else {
            return;
        };
        let mut checks = previous.unwrap_or_default();
        let bucket = match kind {
            Check::Classify => &mut checks.classify,
            Check::Plan => &mut checks.plan,
            Check::Assist => &mut checks.assist,
            Check::Discover => &mut checks.discover,
        };
        let n = if valid {
            &mut bucket.valid
        } else {
            &mut bucket.invalid
        };
        *n = n.saturating_add(1);
        if self.db.set_local(&key, &checks).is_err() {
            tracing::warn!("could not save task matching observations");
        }
    }

    pub(super) fn fit<'a>(
        &self,
        view: &View,
        agent: &str,
        history: &Experience,
        binding: Option<&Binding>,
        max_tokens: u32,
        usage: impl Iterator<Item = &'a ModelUsage>,
    ) -> Result<Fit> {
        let mut fit = Fit::learned(history);
        if let Some(binding) = binding
            && let Endpoint::Local { worker } = &binding.endpoint
        {
            // An unrecognized model gets no catalog bonus. License checks
            // and the worker's own verification are independent of scores.
            if let Ok(model) = worker.model_spec() {
                seed(&mut fit, &model, view.spec.repos.is_empty());
                self.apply_trial_scores(&model.sha256, &mut fit)?;
            }
            if let Some(test) = self.measurement(&binding.endpoint)? {
                for (name, rating) in [
                    ("classify", &mut fit.classify),
                    ("reason", &mut fit.plan),
                    ("code", &mut fit.implement),
                    ("tool", &mut fit.assist),
                ] {
                    if test.report.passed.iter().any(|s| s == name) {
                        rating.prior(500);
                    } else if test.report.failed.iter().any(|s| s == name) {
                        rating.prior(-1000);
                    }
                }
            }
            if let Some(test) = self.review_measurement(&binding.endpoint, max_tokens)? {
                fit.review.prior(test.report.prior());
                let (missed, tested) = test.report.defect_sample();
                fit.review_sample(&history.personal, missed, tested);
            }
            if !view.spec.repos.is_empty()
                && let Some(test) = self.edit_measurement(&binding.endpoint, max_tokens)?
            {
                fit.edits = test.report.scores();
            }
        }
        for row in usage {
            let rating = match row.activity.as_str() {
                "Planning" => &mut fit.plan,
                "Implementing" => &mut fit.implement,
                "Reviewing" => &mut fit.review,
                "Assisting" => &mut fit.assist,
                "Inspecting project" => &mut fit.discover,
                // Intros and diagnostics are not work outcomes.
                _ => continue,
            };
            rating.reliability(row.calls, row.failures, row.interruptions);
        }
        if binding.is_some()
            && let Ok(Some(checks)) = self.db.local::<Checks>(&key(&view.project, agent))
        {
            for (rating, counts) in [
                (&mut fit.classify, checks.classify),
                (&mut fit.plan, checks.plan),
                (&mut fit.assist, checks.assist),
                (&mut fit.discover, checks.discover),
            ] {
                rating.validated(counts.valid, counts.invalid);
            }
        }
        Ok(fit)
    }
}
