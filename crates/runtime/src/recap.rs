//! A device-local catch-up list over the current authorized projection.
//! No delivery claim is stronger than the signed record. Opening the outcome
//! separately checks locally available evidence. Acknowledgements only affect
//! this list and never change a vote, grant, quota or queue.
use super::*;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

#[cfg(test)]
mod tests;

const PAGE: usize = 12;

// Triage order within a project. Prefer a request for direction over another
// task in the same objective continuing to run in parallel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Guidance,
    ReviseGoal,
    AttemptLimit,
    Permission,
    Visual,
    VerifyProposal,
    PublisherHold,
    ReviewerShortage,
    ValidatorShortage,
    SourceHold,
    SourceDelayed,
    Syncing,
    Incomplete,
    SourceFull,
    Correcting,
    Reopened,
    Checkpoint,
    Reviewing,
    Validating,
    Integrating,
    Active,
    Ready,
    Planning,
    Blocked,
    Paused,
    SourceActive,
    Integrated,
    Accepted,
    Dismissed,
}
impl Phase {
    fn attention(self) -> bool {
        matches!(
            self,
            Self::Guidance
                | Self::ReviseGoal
                | Self::AttemptLimit
                | Self::Permission
                | Self::Visual
                | Self::VerifyProposal
                | Self::PublisherHold
                | Self::ReviewerShortage
                | Self::ValidatorShortage
                | Self::SourceHold
                | Self::SourceDelayed
                | Self::Incomplete
        )
    }
}

#[derive(Default, Serialize)]
struct Counts {
    tasks: usize,
    accepted: usize,
    integrated: usize,
    proposals: usize,
    active: usize,
    reviews: usize,
    failed_round_attempts: usize,
    checkpoints: usize,
    reopened: usize,
}

#[derive(Serialize)]
struct Item {
    project: Id,
    name: String,
    source: &'static str,
    maintenance: Option<MaintenanceSource>,
    issue: Option<u64>,
    objective: Option<Id>,
    revision: u32,
    title: String,
    priority: Priority,
    phase: Phase,
    task: Option<Id>,
    candidate: Option<Id>,
    review: Option<kithrail_scheduler::ReviewPath>,
    counts: Counts,
    attention: bool,
    changed: bool,
    paused: bool,
    pending: usize,
    #[serde(skip)]
    fingerprint: Id,
}

impl Item {
    fn key(&self) -> &str {
        self.objective.as_deref().unwrap_or("source/intake")
    }

    fn identify(&mut self, view: &View, changes: impl Serialize, seen: &Map<Id>) {
        self.attention = self.phase.attention();
        self.fingerprint = digest(&("recap-item/v1", view.epoch, &*self, changes));
        self.changed = seen.get(self.key()) != Some(&self.fingerprint);
    }
}

// Limit any descriptive field shown outside the detailed project view.
// A report body, dialogue, diagnostic or free-form reviewer text is never
// included in a catch-up response.
fn title(text: &str) -> String {
    let mut short = text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(170)
        .collect();
    kithrail_project::truncate(&mut short, 180);
    short
}

struct Authority<'a> {
    db: &'a Store,
    policy: &'a Policy,
    at: u64,
    node: &'a str,
    settings: &'a Settings,
    running_reviews: &'a BTreeSet<Id>,
    delayed: &'a BTreeSet<Id>,
    local_validation: bool,
    publisher_hold: bool,
    holds: ReviewHolds,
    screening: trials::ReviewRestrictions,
}

impl Authority<'_> {
    // Only this device's enrollment is visible here. A trusted peer can
    // reconnect or finish setting up its guest. Silence, slots and power
    // restrictions do not establish that a new grant is needed.
    fn has_validator(&self, view: &View, candidate: &Candidate) -> bool {
        self.policy.grants.keys().any(|node| {
            (node != self.node || self.local_validation)
                && self.policy.evaluator(node, self.at).is_some()
                && candidate.allows_validation_on(&view.agents, node)
                && candidate.independent(self.policy, &view.agents, node)
        })
    }

    fn pool(&self, view: &View, candidate: &Candidate) -> kithrail_scheduler::ReviewPath {
        kithrail_scheduler::remaining_reviewers(
            view,
            self.policy,
            candidate,
            self.at,
            |id, agent| {
                if agent.node != self.node {
                    return true;
                }
                if self.holds.get(&candidate.id, id).is_some()
                    || self.screening.reason(id).is_some()
                {
                    return false;
                }
                let Some(binding) =
                    workflow::review_registration(self.settings, view, self.policy, self.node, id)
                else {
                    return false;
                };
                let key = format!("{}/review/{}/{id}", view.project, candidate.id);
                // A running review may itself hold the last authorized
                // call. Check funding only when a new one would be needed.
                if self.running_reviews.contains(&key) {
                    return true;
                }
                let limits = &self.settings.contribution.provider_slots;
                !limits.paused(binding.endpoint.kind())
                    && !self.delayed.contains(&key)
                    && !self.delayed.contains(&format!("provider/{}", binding.id))
                    && self
                        .holds
                        .funded(self.db, view, candidate, id, binding, self.settings)
            },
        )
    }
}

fn next(
    view: &View,
    task: &Task,
    state: State,
    counts: &mut Counts,
    authority: &Authority<'_>,
) -> (Phase, Option<Id>) {
    let mut result = (
        match state {
            State::Cancelled | State::Superseded => return (Phase::Incomplete, None),
            State::Completed => Phase::Accepted,
            _ if task.question.is_some() => Phase::Guidance,
            State::Blocked => Phase::Blocked,
            State::Integration => Phase::Integrating,
            State::Validation => Phase::Validating,
            State::Review => Phase::Reviewing,
            State::Claimed | State::Running => {
                counts.active += 1;
                Phase::Active
            }
            _ if view.attempts_used(task) >= ROUND_LIMIT => Phase::AttemptLimit,
            State::Rejected => Phase::Correcting,
            State::Reopened => Phase::Reopened,
            State::Suspended => Phase::Checkpoint,
            _ => Phase::Ready,
        },
        None,
    );
    if let Some(accepted) = task
        .accepted
        .as_ref()
        .and_then(|id| view.candidates.get(id))
    {
        counts.accepted += 1;
        counts.reviews += accepted.reviews.len();
        return if accepted.changes.is_empty() {
            (Phase::Accepted, Some(accepted.id.clone()))
        } else if accepted.integrated() {
            counts.integrated += 1;
            (Phase::Integrated, Some(accepted.id.clone()))
        } else {
            (Phase::Incomplete, Some(accepted.id.clone()))
        };
    }
    if state == State::Integration
        && let Some(winner) = view.winner(&task.id)
    {
        counts.reviews += winner.reviews.len();
        let phase = if winner.changes.is_empty() {
            Phase::Integrating
        } else if !view.spec.publish {
            counts.proposals += 1;
            Phase::VerifyProposal
        } else if authority.publisher_hold {
            Phase::PublisherHold
        } else {
            Phase::Integrating
        };
        return (phase, Some(winner.id.clone()));
    }
    if (task.question.is_some() || state == State::Rejected)
        && let Some(rejected) = view.recovery(task).and_then(|old| view.correction(old))
    {
        // Point to the findings that actually travel with the saved draft,
        // rather than an older parallel attempt with a lower hash.
        counts.reviews += rejected.reviews.len();
        return (result.0, Some(rejected.id.clone()));
    }
    if matches!(state, State::Review | State::Validation | State::Rejected) {
        for candidate in view
            .candidates
            .values()
            .filter(|c| c.task == task.id && c.round == task.round)
        {
            counts.reviews += candidate.reviews.len();
            let gate = candidate.gate(view.epoch, &view.spec);
            let matching = match (state, gate) {
                (State::Review, Gate::Permission) => Phase::Permission,
                (State::Review, Gate::Visual) => Phase::Visual,
                (State::Review, Gate::Review) => {
                    if authority.pool(view, candidate).feasible() {
                        Phase::Reviewing
                    } else {
                        Phase::ReviewerShortage
                    }
                }
                // A proposal in review can have a parallel draft still
                // eligible for checks. Both remain available to dispatch.
                (State::Validation | State::Review, Gate::Tests) => {
                    if authority.has_validator(view, candidate) {
                        Phase::Validating
                    } else {
                        Phase::ValidatorShortage
                    }
                }
                (State::Rejected, Gate::Failed | Gate::Rejected) => result.0,
                _ => continue,
            };
            // Prefer a viable candidate over a shortage on another proposal
            // for this same task. Separate tasks still need their own checks.
            let rank = |phase| {
                (
                    matches!(phase, Phase::ReviewerShortage | Phase::ValidatorShortage),
                    phase,
                )
            };
            if result.1.is_none() || rank(matching) < rank(result.0) {
                result = (matching, Some(candidate.id.clone()));
            }
        }
    }
    result
}

fn objective(
    view: &View,
    objective: &Objective,
    tasks: &[&Task],
    pending: usize,
    seen: &Map<Id>,
    authority: &Authority<'_>,
) -> Item {
    let at = authority.at;
    let (source, issue) = match view.origins.get(&objective.id) {
        Some(Origin::Github { issue }) => ("github", Some(issue.number)),
        Some(Origin::Review { .. }) => ("follow_up", None),
        None if view.maintenance.contains_key(&objective.id) => ("maintenance", None),
        None => ("direct", None),
    };
    let mut counts = Counts {
        tasks: tasks.len(),
        ..Default::default()
    };
    let mut changes = Vec::with_capacity(tasks.len());
    let mut primary = None;
    let blocked = goals::cancelled_dependencies(tasks.iter().copied());
    for task in tasks {
        let state = view.state(task, at);
        let lost_dependency = blocked.contains(task.id.as_str());
        let failed = view.failed_attempts(task);
        counts.failed_round_attempts += failed;
        counts.checkpoints +=
            usize::from(!task.cancelled && !lost_dependency && view.recovery(task).is_some());
        counts.reopened += usize::from(task.round > 0);
        let (phase, candidate) = if lost_dependency {
            (Phase::Blocked, None)
        } else {
            next(view, task, state, &mut counts, authority)
        };
        // Include stable candidate and attempt identities so a replacement
        // with identical totals still reappears. Ignore lease heartbeats.
        changes.push((
            &task.id,
            task.round,
            state,
            failed,
            candidate.clone(),
            view.active(&task.id, at).map(|a| a.id.as_str()),
            view.recovery(task).map(|a| a.id.as_str()),
        ));
        let key = (phase, Reverse(task.priority), &task.id, candidate);
        if primary.as_ref().is_none_or(|current| &key < current) {
            primary = Some(key);
        }
    }
    let (mut phase, task, candidate) = match primary {
        Some((phase, _, task, candidate)) => (phase, Some(task.clone()), candidate),
        None => (Phase::Planning, None, None),
    };
    if view.dismissed.contains(&objective.id) {
        phase = Phase::Dismissed;
    } else if pending > 0 {
        phase = Phase::Syncing;
    } else if goals::problem(view, objective).is_some() {
        phase = Phase::ReviseGoal;
    } else if counts.tasks > 0 && counts.tasks == counts.accepted && !phase.attention() {
        phase = if counts.integrated > 0 {
            Phase::Integrated
        } else {
            Phase::Accepted
        };
    } else if view.paused && !phase.attention() {
        phase = Phase::Paused;
    }
    let mut row = Item {
        project: view.project.clone(),
        name: title(&view.spec.name),
        source,
        maintenance: view.maintenance.get(&objective.id).cloned(),
        issue,
        objective: Some(objective.id.clone()),
        revision: objective.revision,
        title: title(&objective.title),
        priority: objective.priority,
        phase,
        task,
        review: candidate
            .as_ref()
            .filter(|_| matches!(phase, Phase::ReviewerShortage | Phase::Reviewing))
            .and_then(|id| view.candidates.get(id))
            .map(|c| authority.pool(view, c)),
        candidate,
        counts,
        attention: false,
        changed: false,
        paused: view.paused,
        pending,
        fingerprint: String::new(),
    };
    row.identify(view, changes, seen);
    row
}

fn source(view: &View, status: &Value, pending: usize, seen: &Map<Id>) -> Item {
    let settings = &status["settings"];
    let issues = status["issues"].as_u64().unwrap_or_default();
    let reviews = status["follow_ups"].as_u64().unwrap_or_default();
    let limit = settings["limit"].as_u64().unwrap_or_default();
    let phase = if pending > 0 {
        Phase::Syncing
    } else if !status["hold"].is_null() {
        Phase::SourceHold
    } else if !status["cursor"]["problem"].is_null() {
        Phase::SourceDelayed
    } else if limit > 0
        && ((!settings["issues"].is_null() && issues >= limit)
            || (settings["follow_ups"] == true && reviews >= limit))
    {
        Phase::SourceFull
    } else {
        Phase::SourceActive
    };
    let mut row = Item {
        project: view.project.clone(),
        name: title(&view.spec.name),
        source: "intake",
        maintenance: None,
        issue: None,
        objective: None,
        revision: 0,
        title: format!("Continuous work · {issues} open issues · {reviews} review follow-ups"),
        priority: Priority::Improvement,
        phase,
        task: None,
        candidate: None,
        review: None,
        counts: Counts::default(),
        attention: false,
        changed: false,
        paused: view.paused,
        pending,
        fingerprint: String::new(),
    };
    row.identify(view, &status["revision"], seen);
    row
}

fn key(project: &str) -> String {
    format!("recap/v1/{project}")
}

impl Runtime {
    /// Page cursors bind the complete current projection. Late events or
    /// local acknowledgements require a fresh first page, never an offset
    /// into a reordered list. Authorization is checked every time.
    pub(crate) fn recap(
        &self,
        project: Option<&str>,
        include_read: bool,
        after: Option<&str>,
        mark_seen: Option<&str>,
    ) -> Result<Value> {
        let _guard = self
            .recap_lock
            .try_lock()
            .context("a project recap is already running")?;
        ensure!(
            project.is_none_or(valid_name) && mark_seen.is_none_or(valid_hash),
            "invalid recap scope or revision"
        );
        let node = self.db.identity().id();
        let at = now();
        // A zero-slot provider may still finish a specific review. Keep the
        // settings and active keys from the same admission snapshot.
        let (settings, running_reviews, delayed, volunteer) = {
            let state = self.state.lock();
            let running = state
                .jobs
                .values()
                .filter(|job| matches!(job.op, Operation::Review { .. }))
                .map(|job| job.key.clone())
                .collect::<BTreeSet<_>>();
            let delayed = state
                .retry
                .iter()
                .filter(|(_, until)| **until > at)
                .map(|(key, _)| key.clone())
                .collect::<BTreeSet<_>>();
            // An active offer can enable checks on its exact snapshot while
            // ordinary work is paused. Keep other projects' grants intact.
            let volunteer = state
                .offer
                .as_ref()
                .filter(|_| state.execution_rules().enabled)
                .cloned();
            (state.settings.clone(), running, delayed, volunteer)
        };
        let mut rows = vec![];
        let mut marks = Map::new();
        for p in self.db.projects()? {
            if project.is_some_and(|id| id != p) {
                continue;
            }
            let charter = self.db.charter(&p)?;
            let policy = charter.current();
            if policy.grant(&node, at).is_err() {
                continue;
            }
            let v = self.access(&p)?;
            let authority = Authority {
                db: &self.db,
                policy,
                at,
                node: &node,
                settings: &settings,
                running_reviews: &running_reviews,
                delayed: &delayed,
                local_validation: settings.projects.get(&p).is_some_and(|a| {
                    (a.validation || volunteer.as_ref().is_some_and(|offer| offer.covers(&v)))
                        && (!a.replicated_input || v.spec.git_metadata.is_empty())
                        && a.covers(&v)
                }),
                // A pause also makes a grant unusable. Keep it distinct from
                // a request for new authority, and never guess a peer's state.
                publisher_hold: !policy.allow_publish
                    || (policy.publisher == node
                        && v.spec.publish
                        && !v.paused
                        && !v.spec.repos.is_empty()
                        && !publishing::local_publisher(&node, &v, policy, &settings).valid),
                screening: self.review_restrictions(&v, &settings),
                holds: if v
                    .candidates
                    .values()
                    .any(|c| c.validator.is_some() && !c.integrated() && !c.reopened)
                {
                    ReviewHolds::read(&self.db, &p)?
                } else {
                    ReviewHolds::default()
                },
            };
            let pending = self.db.pending(&p)?;
            let seen = self.db.local::<Map<Id>>(&key(&p))?.unwrap_or_default();
            let mut by_objective: BTreeMap<&str, Vec<&Task>> = BTreeMap::new();
            for task in v.tasks.values().filter(|t| {
                v.objectives
                    .get(&t.objective)
                    .is_some_and(|o| o.revision == t.revision)
            }) {
                by_objective.entry(&task.objective).or_default().push(task);
            }
            if v.intake.as_ref().is_some_and(|i| i.settings.is_some()) {
                let status = self.intake_status(&v)?;
                if status["publisher"] == true {
                    rows.push(source(&v, &status, pending, &seen));
                }
            }
            for o in v.objectives.values() {
                let tasks = by_objective
                    .get(o.id.as_str())
                    .map_or(&[][..], Vec::as_slice);
                rows.push(objective(&v, o, tasks, pending, &seen, &authority));
            }
            marks.insert(p, seen);
        }
        ensure!(
            project.is_none_or(|p| marks.contains_key(p)),
            "project is not available on this device"
        );
        let total = rows.len();
        let changes = rows.iter().filter(|row| row.changed).count();
        let attention = rows.iter().filter(|row| row.attention).count();
        rows.retain(|row| include_read || row.changed);
        rows.sort_by(|a, b| {
            let rank = |r: &Item| {
                (
                    Reverse(r.attention),
                    Reverse(r.priority),
                    Reverse(r.changed),
                    r.phase,
                )
            };
            rank(a)
                .cmp(&rank(b))
                .then_with(|| (&a.project, &a.objective).cmp(&(&b.project, &b.objective)))
        });
        let projection = digest(&(
            "recap/v1",
            &node,
            project,
            include_read,
            rows.iter()
                .map(|r| (&r.fingerprint, r.changed))
                .collect::<Vec<_>>(),
        ));
        let start = if let Some(cursor) = after {
            let (offset, hash) = cursor.split_once('.').context("invalid recap cursor")?;
            let offset = offset.parse::<usize>()?;
            ensure!(
                hash == projection
                    && offset.is_multiple_of(PAGE)
                    && offset > 0
                    && offset < rows.len(),
                "project progress changed. Refresh the recap"
            );
            offset
        } else {
            0
        };
        let end = (start + PAGE).min(rows.len());
        let next = (end < rows.len()).then(|| format!("{end}.{projection}"));
        let visible = &rows[start..end];
        let revision = digest(&("recap-page/v1", projection, start, end));
        if let Some(expected) = mark_seen {
            ensure!(
                expected == revision,
                "project progress changed. Refresh before marking these updates seen"
            );
            let mut dirty = std::collections::BTreeSet::new();
            let mut marked = 0;
            for row in visible.iter().filter(|r| r.changed) {
                dirty.insert(&row.project);
                marks
                    .get_mut(&row.project)
                    .unwrap()
                    .insert(row.key().into(), row.fingerprint.clone());
                marked += 1;
            }
            ensure!(marked > 0, "no new updates on this page");
            let batch = dirty
                .into_iter()
                .map(|p| (key(p), json!(marks[p])))
                .collect::<Vec<_>>();
            self.db.set_local_batch(
                &batch
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.clone()))
                    .collect::<Vec<_>>(),
            )?;
            return Ok(json!({"marked":marked}));
        }
        Ok(
            json!({"at":at,"projects":marks.len(),"total":total,"changed":changes,
            "attention":attention,"start":start,"visible":rows.len(),"next":next,"revision":revision,"items":visible}),
        )
    }
}
