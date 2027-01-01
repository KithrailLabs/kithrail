//! A publisher can admit bounded, lower-priority work into the same signed
//! objective log as a direct request. Intake never changes execution grants.
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueSelection {
    Labelled,
    Collaborators,
    Open,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueFeed {
    pub remote: String,
    // IDs cross the desktop boundary as decimal strings to avoid rounding.
    pub repository_id: Id,
    pub selection: IssueSelection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeSettings {
    pub issues: Option<IssueFeed>,
    pub follow_ups: bool,
    pub limit: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Intake {
    pub grant: Id,
    pub epoch: u64,
    pub spec: Id,
    pub settings: Option<IntakeSettings>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Issue {
    pub remote: String,
    pub repository_id: Id,
    pub issue_id: Id,
    pub number: u64,
    pub labelled: bool,
    pub collaborator: bool,
}

/// Local intake can explain a rejection without retaining the rejected text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueTextProblem {
    TooLong,
    Invalid,
    Reserved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    pub grant: Id,
    pub title: String,
    pub verification: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Origin {
    Github { issue: Issue },
    Review { candidate: Id, reviewer: Id },
}

fn positive_id(v: &str) -> bool {
    !v.starts_with('0') && v.bytes().all(|b| b.is_ascii_digit()) && v.parse::<u64>().is_ok()
}

fn plain(s: &str) -> bool {
    s.chars().all(|c| {
        (!c.is_control() || matches!(c, '\n' | '\t'))
            && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

impl IntakeSettings {
    pub fn check(&self, spec: &ProjectSpec) -> Result<()> {
        ensure!(
            (self.issues.is_some() || self.follow_ups) && (1..=8).contains(&self.limit),
            "choose at least one source and a limit from one to eight"
        );
        ensure!(
            spec.repos.iter().any(|r| !r.writable.is_empty()) && !spec.checks.is_empty(),
            "continuous work needs an editable repository and mandatory checks"
        );
        if let Some(feed) = &self.issues {
            ensure!(
                positive_id(&feed.repository_id)
                    && spec
                        .repos
                        .iter()
                        .any(|r| r.remote == feed.remote && !r.writable.is_empty()),
                "use the verified GitHub identity of an editable project repository"
            );
        }
        Ok(())
    }
}

impl Issue {
    pub fn objective_id(&self) -> Id {
        digest(&("github-issue/v1", &self.repository_id, &self.issue_id))
    }

    pub fn selected(&self, feed: &IssueFeed) -> bool {
        self.remote == feed.remote
            && self.repository_id == feed.repository_id
            && positive_id(&self.issue_id)
            && (1..=u32::MAX as u64).contains(&self.number)
            && match feed.selection {
                IssueSelection::Labelled => self.labelled,
                IssueSelection::Collaborators => self.collaborator,
                IssueSelection::Open => true,
            }
    }

    pub fn description(&self, title: &str, body: &str) -> Result<String> {
        self.checked_description(title, body)
            .map_err(|reason| match reason {
                IssueTextProblem::Reserved => {
                    anyhow::anyhow!("reserved requests require a direct instruction")
                }
                _ => anyhow::anyhow!("issue needs a clear title and a bounded, plain-text report"),
            })
    }

    pub fn checked_description(&self, title: &str, body: &str) -> Result<String, IssueTextProblem> {
        if title.len() > 512 || body.len() > 8192 {
            return Err(IssueTextProblem::TooLong);
        }
        if title.contains('\n')
            || !plain(title)
            || !plain(body)
            || title.trim().is_empty()
            || !(substantive(title) || substantive(body))
        {
            return Err(IssueTextProblem::Invalid);
        }
        if minimum_risk(title) == Risk::Reserved || minimum_risk(body) == Risk::Reserved {
            return Err(IssueTextProblem::Reserved);
        }
        Ok(if body.trim().is_empty() {
            title.trim().to_owned()
        } else {
            format!("{}\n\n{}", title.trim(), body.trim())
        })
    }
}

impl Suggestion {
    /// Some reviewers write a sentence declining the invitation in the
    /// title or verification field. This conservative filter only affects
    /// new work. Changing check() would invalidate signed history on replay.
    pub fn requests_work(&self) -> bool {
        fn declines(text: &str) -> bool {
            let lower = text.to_ascii_lowercase();
            let words: Vec<_> = lower
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .take(10)
                .collect();
            let subject = match words.as_slice() {
                ["none"] | ["not", "applicable"] | ["nothing", "to", "do", ..] => return true,
                ["no", "additional" | "further" | "other", rest @ ..] | ["no", rest @ ..] => rest,
                _ => return false,
            };
            let predicate = match subject {
                ["follow", "up", rest @ ..]
                | [
                    "followup" | "change" | "changes" | "improvements" | "suggestions" | "action"
                    | "work" | "verification",
                    rest @ ..,
                ] => rest,
                _ => return false,
            };
            matches!(
                predicate,
                [] | [
                    "is" | "are",
                    "needed" | "required" | "necessary" | "warranted",
                    ..
                ] | ["needed" | "required" | "necessary" | "warranted", ..]
            )
        }
        !declines(&self.title) && !declines(&self.verification)
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            valid_hash(&self.grant)
                && self.title.len() <= 256
                && self.verification.len() <= 512
                && !self
                    .title
                    .trim()
                    .eq_ignore_ascii_case(self.verification.trim())
                && [&self.title, &self.verification].iter().all(|s| {
                    plain(s)
                        && !s.contains('\n')
                        && substantive(s)
                        && minimum_risk(s) == Risk::Routine
                }),
            "a follow-up needs a distinct routine improvement and a way to verify it"
        );
        Ok(())
    }
}

impl View {
    pub fn active_intake(&self) -> Option<(&str, &IntakeSettings)> {
        let intake = self.intake.as_ref()?;
        let settings = intake.settings.as_ref()?;
        if self.epoch != intake.epoch || self.publication_path(&intake.spec).is_err() {
            return None;
        }
        Some((&intake.grant, settings))
    }

    pub fn intake_revision(&self) -> Option<&str> {
        self.intake.as_ref().map(|i| i.grant.as_str())
    }

    /// Only an original report has the signed title/body layout. A direct
    /// revision, including one that restores a dismissed report, may be a
    /// multiline list of explicit deliverables instead.
    pub fn issue_title<'a>(&self, o: &'a Objective) -> Option<&'a str> {
        if o.revision == 1 && matches!(self.origins.get(&o.id), Some(Origin::Github { .. })) {
            o.title.lines().next()
        } else {
            None
        }
    }

    pub fn needs_plan(&self, o: &Objective) -> bool {
        !o.planned && !self.dismissed.contains(&o.id)
    }

    /// A revision keeps its origin and occupies the same intake slot.
    /// Dismiss only the current request, preserving earlier deliveries.
    pub fn dismissible(&self, id: &str) -> bool {
        let Some(o) = self.objectives.get(id) else {
            return false;
        };
        if !self.origins.contains_key(id) || self.dismissed.contains(id) {
            return false;
        }
        let mut pending = !o.planned;
        for t in self
            .tasks
            .values()
            .filter(|t| t.objective == id && t.revision == o.revision)
        {
            if t.accepted.is_some() {
                return false;
            }
            pending |= !t.cancelled;
        }
        pending
            && !self.candidates.values().any(|c| {
                self.tasks.get(&c.task).is_some_and(|t| {
                    if t.objective != id {
                        return false;
                    }
                    // An unfinished publication still needs reconciliation
                    // even when a newer request superseded the old plan.
                    if t.revision != o.revision {
                        return !c.staged.is_empty() && !c.integrated();
                    }
                    !c.staged.is_empty()
                        || c.integrated()
                        || (self.spec.publish && c.gate(self.epoch, &self.spec) == Gate::Approved)
                })
            })
    }

    /// Scan tasks once, even after years of completed issue history. Count
    /// each open objective once regardless of the number of parallel tasks.
    pub fn pending_intake(&self) -> std::collections::BTreeMap<&str, &Origin> {
        let mut pending = std::collections::BTreeMap::new();
        if self.origins.is_empty() {
            return pending;
        }
        for (id, origin) in &self.origins {
            if self.objectives.get(id).is_some_and(|o| self.needs_plan(o)) {
                pending.insert(id.as_str(), origin);
            }
        }
        for t in self
            .tasks
            .values()
            .filter(|t| !t.cancelled && t.accepted.is_none())
        {
            if let Some(origin) = self.origins.get(&t.objective)
                && self
                    .objectives
                    .get(&t.objective)
                    .is_some_and(|o| o.revision == t.revision)
            {
                pending.insert(t.objective.as_str(), origin);
            }
        }
        pending
    }

    pub fn intake_count(&self, issues: bool) -> usize {
        self.pending_intake()
            .values()
            .filter(|source| matches!(source, Origin::Github { .. }) == issues)
            .count()
    }

    pub fn known_issue(&self, issue: &Issue) -> bool {
        self.objectives.contains_key(&issue.objective_id())
            || self.origins.values().any(|source| {
                matches!(source, Origin::Github { issue: old } if old.issue_id == issue.issue_id
                || (old.repository_id == issue.repository_id && old.number == issue.number))
            })
    }

    // An accepted improvement cannot start a chain of improvements.
    pub fn suggestion_grant(&self, task: &Task) -> Option<&str> {
        let (grant, settings) = self.active_intake()?;
        (settings.follow_ups
            && task.work.risk == Risk::Routine
            && !matches!(
                self.origins.get(&task.objective),
                Some(Origin::Review { .. })
            ))
        .then_some(grant)
    }

    fn suggestion(&self, candidate: &str, reviewer: &str) -> Option<&Suggestion> {
        let c = self.candidates.get(candidate)?;
        let t = self.tasks.get(&c.task)?;
        let o = self.objectives.get(&t.objective)?;
        let vote = c.reviews.get(reviewer)?;
        let idea = vote.suggestion.as_ref()?;
        if !vote.approve
            || vote.blocking
            || c.reopened
            || c.invalidated_by.is_some()
            || c.risk != Risk::Routine
            || c.epoch != self.epoch
            || self.suggestion_grant(t)? != idea.grant
            || t.accepted.as_deref() != Some(candidate)
            || t.revision != o.revision
            || self.tasks.values().any(|other| {
                other.objective == t.objective
                    && other.revision == t.revision
                    && (other.cancelled || other.accepted.is_none())
            })
            || self.origins.values().any(|origin| {
                matches!(origin,
                Origin::Review { candidate: previous, .. } if previous == candidate)
            })
            || self.similar_work(&idea.title)
        {
            return None;
        }
        Some(idea)
    }

    pub fn next_suggestion(&self) -> Option<Action> {
        let (grant, settings) = self.active_intake()?;
        if self.paused
            || !settings.follow_ups
            || self.intake_count(false) >= usize::from(settings.limit)
        {
            return None;
        }
        // One follow-up at most per accepted change. Stable order even when
        // replicas received two suggestions in opposite orders.
        self.publication_order.iter().find_map(|candidate| {
            let c = self.candidates.get(candidate)?;
            c.reviews.keys().find_map(|reviewer| {
                if !self.suggestion(candidate, reviewer)?.requests_work() {
                    return None;
                }
                Some(Action::FollowUp {
                    grant: grant.into(),
                    candidate: candidate.clone(),
                    reviewer: reviewer.clone(),
                })
            })
        })
    }

    pub(crate) fn admit(&mut self, e: &Event, grant: &str) -> Result<()> {
        let (active, settings) = self
            .active_intake()
            .context("intake is disabled or obsolete")?;
        ensure!(
            !self.paused && grant == active,
            "intake paused or grant changed"
        );
        let mut review_task = None;
        let (id, title, priority, origin) = match &e.action {
            Action::ImportIssue {
                issue, title, body, ..
            } => {
                let feed = settings
                    .issues
                    .as_ref()
                    .context("issue intake is disabled")?;
                ensure!(
                    issue.selected(feed)
                        && !self.known_issue(issue)
                        && self.intake_count(true) < usize::from(settings.limit),
                    "issue is ineligible, already queued or above the intake limit"
                );
                (
                    issue.objective_id(),
                    issue.description(title, body)?,
                    Priority::Improvement,
                    Origin::Github {
                        issue: issue.clone(),
                    },
                )
            }
            Action::FollowUp {
                candidate,
                reviewer,
                ..
            } => {
                ensure!(
                    self.intake_count(false) < usize::from(settings.limit),
                    "review follow-up limit reached"
                );
                let idea = self
                    .suggestion(candidate, reviewer)
                    .context("stale or duplicate follow-up")?;
                // The reviewer has already supplied one precise change and
                // its independent check. A new model plan could split the
                // check into a second implementation, or drop it entirely.
                let previous = &self.tasks[&self.candidates[candidate].task].work;
                let mut needs = previous.needs.clone();
                self.spec.apply_minima(&mut needs);
                review_task = Some(Work {
                    key: "followup".into(),
                    title: idea.title.trim().into(),
                    criteria: vec![idea.verification.trim().into()],
                    domain: previous.domain.clone(),
                    risk: Risk::Routine,
                    needs,
                    depends: vec![],
                });
                (
                    digest(&("review-follow-up/v1", candidate)),
                    format!(
                        "{}\n\nVerify by meeting this criterion\n{}",
                        idea.title.trim(),
                        idea.verification.trim()
                    ),
                    Priority::Evolution,
                    Origin::Review {
                        candidate: candidate.clone(),
                        reviewer: reviewer.clone(),
                    },
                )
            }
            _ => anyhow::bail!("unexpected intake action"),
        };
        ensure!(
            !self.objectives.contains_key(&id)
                && !self
                    .objectives
                    .values()
                    .any(|o| o.title.trim().eq_ignore_ascii_case(title.trim())),
            "objective already exists"
        );
        let goal = Goal {
            persistent: true,
            target: None,
        };
        goal.check(&self.spec)?;
        self.goals.insert(id.clone(), goal);
        self.origins.insert(id.clone(), origin);
        self.objectives.insert(
            id.clone(),
            Objective {
                id: id.clone(),
                title,
                priority,
                revision: 1,
                created: e.time,
                planned: false,
            },
        );
        if let Some(task) = review_task {
            self.define_plan(&id, 1, &[task], e.time)?;
        }
        Ok(())
    }
}
