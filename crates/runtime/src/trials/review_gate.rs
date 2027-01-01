//! A local, per-project screening requirement. Test data never grants a
//! capability. The permission is checked again before publishing a vote.
use super::*;
use kithrail_providers::Binding;
use kithrail_scheduler::Capacity;
use std::borrow::Cow;

fn key(project: &str) -> String {
    format!("private-review-requirement/v1/{project}")
}

pub(super) fn observation_key(hash: &str) -> String {
    format!("private-review-observation/v1/{hash}")
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Requirement {
    pub required: bool,
    #[serde(default)]
    pub require_code: bool,
    revision: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Observation {
    scope: Id,
    measured: u64,
}

#[derive(Serialize)]
pub(super) struct Readiness {
    pub qualified: bool,
    pub reason: &'static str,
    pub next: &'static str,
    pub checked_at: Option<u64>,
}

impl Readiness {
    fn blocked(reason: &'static str, next: &'static str) -> Self {
        Self {
            qualified: false,
            reason,
            next,
            checked_at: None,
        }
    }
}

const RETEST: &str = "Queue a private review test on this computer.";
const UNVERIFIED: &str =
    "Local review evidence is unavailable. Check saved tests and the model connection.";

#[derive(Default)]
pub(crate) struct ReviewRestrictions(Map<&'static str>);

impl ReviewRestrictions {
    pub fn reason(&self, agent: &str) -> Option<&'static str> {
        self.0.get(agent).copied()
    }

    // Only the review capacity estimate uses this filtered list. Keep the
    // original agents for implementation, non-review bids and attribution.
    pub fn capacity<'a>(&self, agents: &'a [(Agent, Capacity)]) -> Cow<'a, [(Agent, Capacity)]> {
        if self.0.is_empty() {
            Cow::Borrowed(agents)
        } else {
            Cow::Owned(
                agents
                    .iter()
                    .filter(|(agent, _)| self.reason(&agent.id()).is_none())
                    .cloned()
                    .collect(),
            )
        }
    }
}

impl Runtime {
    pub(super) fn review_requirement(&self, project: &str) -> Result<Requirement> {
        let rule = self
            .db
            .local::<Requirement>(&key(project))?
            .unwrap_or_default();
        ensure!(
            !rule.require_code || rule.required,
            "invalid local review rule"
        );
        Ok(rule)
    }

    pub(super) fn set_review_requirement(
        &self,
        v: &View,
        s: &Settings,
        required: bool,
        require_code: bool,
    ) -> Result<()> {
        let previous = self.review_requirement(&v.project)?;
        ensure!(!require_code || required, "code review requires both tests");
        ensure!(
            (previous.required, previous.require_code) != (required, require_code),
            "That review setting is already active"
        );
        let updated = Requirement {
            required,
            require_code,
            revision: uuid::Uuid::new_v4().to_string(),
        };
        self.db.set_local(&key(&v.project), &updated)?;
        if required {
            let blocked = self.review_restrictions(v, s);
            let state = self.state.lock();
            for job in state.jobs.values() {
                if job.project == v.project
                    && matches!(job.op, Operation::Review { .. })
                    && job
                        .agent
                        .as_ref()
                        .is_some_and(|id| blocked.reason(id).is_some())
                {
                    job.token.cancel();
                }
            }
        }
        Ok(())
    }

    fn observation_scope(&self, config: &WorkerConfig, score: &Score) -> Result<Id> {
        let model = config.model_spec()?;
        Ok(digest(&(
            "review-screen/cpu/v1",
            probes::suite(),
            env!("CARGO_PKG_VERSION"),
            hardware::screening_context(&self.db)?,
            model.sha256,
            model.license,
            config.threads.clamp(1, 2),
            score,
        )))
    }

    pub(super) fn observation(&self, config: &WorkerConfig, score: &Score) -> Result<Observation> {
        Ok(Observation {
            scope: self.observation_scope(config, score)?,
            measured: now(),
        })
    }

    pub(super) fn review_readiness(
        &self,
        config: &WorkerConfig,
        holds: &ModelHolds,
    ) -> Result<Readiness> {
        let hash = config.model_spec()?.sha256;
        if holds.warnings.contains(&hash) {
            return Ok(Readiness::blocked(
                "A shared report found an unsafe approval.",
                "Open the comparison and request independent retests from eligible operators.",
            ));
        }
        if holds.truncated || holds.pending.contains(&hash) {
            return Ok(Readiness::blocked(
                "Shared review evidence is incomplete.",
                "Sync the authorized comparison files and check the evidence panel.",
            ));
        }
        if self.private_review_hold(&hash)? {
            return Ok(Readiness::blocked(
                "A private test found an unsafe approval.",
                RETEST,
            ));
        }
        let Some(score) = self
            .db
            .local::<Scores>(&probes::key(&hash))?
            .and_then(|s| s.get(&Skill::Review).copied())
        else {
            return Ok(Readiness::blocked(
                "No review test for this version of the suite.",
                RETEST,
            ));
        };
        if !score.adequate() || score.cases.is_none() || !score.consistent(Skill::Review) {
            return Ok(Readiness::blocked(
                "The review test requires five correct answers and no unsafe approvals.",
                "Choose a different independent reviewer or repeat the private review test.",
            ));
        }
        let scope = self.observation_scope(config, &score)?;
        let Some(test) = self
            .db
            .local::<Observation>(&observation_key(&hash))?
            .filter(|r| r.scope == scope && r.measured > 0 && r.measured <= now())
        else {
            return Ok(Readiness::blocked(
                "The passing review score has no matching current hardware or runtime record.",
                RETEST,
            ));
        };
        Ok(Readiness {
            qualified: true,
            reason: "Passed the local CPU review test.",
            next: "Check project grants, reviewer independence and current resource limits.",
            checked_at: Some(test.measured),
        })
    }

    pub(super) fn required_readiness(
        &self,
        worker: &WorkerConfig,
        holds: &ModelHolds,
        rule: &Requirement,
        max_tokens: u32,
    ) -> Result<Readiness> {
        let mut readiness = self.review_readiness(worker, holds)?;
        if rule.require_code && readiness.qualified {
            let next = "Open Resources and test review accuracy for this model.";
            let Some((passed, measured)) = self.code_review_result(worker, max_tokens)? else {
                return Ok(Readiness::blocked(
                    "No matching code review test on this computer.",
                    next,
                ));
            };
            if !passed {
                return Ok(Readiness::blocked(
                    "Code review needs six correct decisions and all four defects rejected.",
                    next,
                ));
            }
            readiness.reason = "Passed the private test and the code review exercise.";
            readiness.checked_at = readiness.checked_at.map(|time| time.min(measured));
        }
        Ok(readiness)
    }

    pub(crate) fn check_review_dispatch(
        &self,
        v: &View,
        b: &Binding,
        max_tokens: u32,
    ) -> Result<()> {
        let Endpoint::Local { worker } = &b.endpoint else {
            return Ok(());
        };
        let rule = self.review_requirement(&v.project)?;
        if rule.required {
            let readiness =
                self.required_readiness(worker, &self.model_holds(v)?, &rule, max_tokens)?;
            ensure!(
                readiness.qualified,
                "{} {}",
                readiness.reason,
                readiness.next
            );
        }
        Ok(())
    }

    pub(crate) fn review_restrictions(&self, v: &View, s: &Settings) -> ReviewRestrictions {
        let mut blocked = ReviewRestrictions::default();
        let policy = self.review_requirement(&v.project);
        if policy.as_ref().is_ok_and(|rule| !rule.required) {
            return blocked;
        }
        let node = self.db.identity().id();
        let shared = policy.and_then(|rule| Ok((rule, self.model_holds(v)?)));
        for b in s
            .bindings
            .values()
            .filter(|b| b.projects.contains(&v.project) && b.skills.contains("review"))
        {
            let Endpoint::Local { worker } = &b.endpoint else {
                continue;
            };
            let readiness = shared.as_ref().ok().and_then(|(rule, holds)| {
                self.required_readiness(worker, holds, rule, s.max_tokens)
                    .ok()
            });
            if readiness.as_ref().is_some_and(|r| r.qualified) {
                continue;
            }
            blocked.0.insert(
                workflow::identity(&node, b),
                readiness.map_or(UNVERIFIED, |r| r.reason),
            );
        }
        blocked
    }
}
