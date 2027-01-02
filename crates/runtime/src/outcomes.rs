//! A local, on-demand account of an objective. Reopen the actual proof
//! objects outside the dashboard refresh path. Never promote a signature
//! alone to a locally checked result or imply a deployment took place.
use super::*;
use kithrail_isolation::Report;
use std::{borrow::Cow, collections::BTreeSet};

const PAGE: usize = 8;
const HISTORY: usize = 5;

/// One checked proposal can include earlier integrations. Several proposals
/// on the same base have only been checked separately, even if all passed.
#[derive(Default)]
struct Verified {
    proposals: usize,
    integrated: usize,
    documents: usize,
}

impl Verified {
    fn summary(&self, tasks: usize) -> Option<&'static str> {
        if tasks == 0 || self.proposals + self.integrated + self.documents != tasks {
            return None;
        }
        Some(match self.proposals {
            0 if self.integrated == 0 => "accepted_document",
            0 => "integrated",
            1 => "verified_proposal",
            _ => "separate_proposals",
        })
    }
}

fn brief(s: &str, limit: usize) -> String {
    let mut value = s.to_owned();
    kithrail_project::truncate(&mut value, limit);
    value
}

// A later change to operator groups must never change the description
// of an earlier vote. The signed charter has one entry per epoch, from 1.
fn review_basis(charter: &kithrail_identity::Charter, epoch: u64) -> Result<&'static str> {
    let policy = epoch
        .checked_sub(1)
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| charter.chain.get(index))
        .map(|signed| &signed.value)
        .filter(|policy| policy.epoch == epoch)
        .context("missing review policy for this proposal")?;
    Ok(if policy.public_reviews.is_some() {
        "operators"
    } else {
        "agents"
    })
}

fn instruction(state: State, saved: bool) -> &'static str {
    match state {
        State::Proposed | State::Ready => "Waiting for an eligible worker with capacity.",
        State::Claimed | State::Running => "A worker has claimed this task.",
        State::Validation => "Waiting for isolated checks on a trusted device.",
        State::Review => "Check the remaining independent reviews and required approvals.",
        State::Integration => "Check the publisher route and current repository base.",
        State::Completed => "The project recorded acceptance.",
        State::Blocked => "Check dependencies, unresolved questions and the current objective.",
        State::Suspended if saved => "Resume from the saved draft when capacity and access allow.",
        State::Suspended => {
            "Work was interrupted. An eligible worker can retry when capacity and access allow."
        }
        State::Rejected => "Use the recorded findings to correct the proposal.",
        State::Reopened => "A later defect needs correction and a fresh review.",
        State::Superseded => "A newer instruction replaced this revision.",
        State::Cancelled => "This task was cancelled. Revise the objective to replace it.",
    }
}

impl Runtime {
    pub(super) fn inspect_result(&self, v: &View, c: &Candidate) -> Result<()> {
        // A signed merge advances the base. Reconstruct only across
        // continuous receipts, never across an unrelated specification edit.
        let base = if c.spec == digest(&v.spec) {
            Cow::Borrowed(v)
        } else {
            ensure!(c.integrated(), "the project's base changed");
            let (spec, path) = v.publication_path(&c.spec)?;
            ensure!(
                path.first().is_some_and(|first| first.id == c.id),
                "missing integration record"
            );
            let mut prior = v.clone();
            prior.spec = spec;
            prior
                .publication_order
                .truncate(v.publication_order.len() - path.len());
            // Preserve which task was final at the time of submission.
            for later in path {
                if let Some(t) = prior.tasks.get_mut(&later.task) {
                    t.accepted = None
                }
            }
            Cow::Owned(prior)
        };
        self.load_change(&base, c)?;
        self.verify(&base, c)
    }

    fn result_row(
        &self,
        v: &View,
        t: &Task,
        c: &Candidate,
        chosen: bool,
        available: &workflow::Inputs,
    ) -> Value {
        let gate = c.gate(v.epoch, &v.spec);
        let current = !t.cancelled
            && c.round == t.round
            && gate != Gate::Stale
            && t.accepted.as_ref().is_none_or(|key| key == &c.id);
        let mut problem = None;
        let verified = if current
            && chosen
            && matches!(gate, Gate::Approved | Gate::Adopted | Gate::Published)
        {
            self.inspect_result(v, c)
                .map_err(|e| problem = Some(brief(&e.to_string(), 350)))
                .is_ok()
        } else {
            false
        };
        let status = if !current {
            "historical"
        } else if c.integrated() {
            if c.changes.is_empty() {
                "accepted_document"
            } else {
                "integrated"
            }
        } else if !c.staged.is_empty() {
            "publication_in_progress"
        } else if verified {
            "verified_proposal"
        } else if problem.is_some() {
            "evidence_needed"
        } else if matches!(gate, Gate::Rejected | Gate::Failed) {
            "rejected"
        } else if gate == Gate::Approved {
            "other_proposal"
        } else {
            "pending"
        };
        let target = c.measurement.as_ref();
        let checks = c
            .findings()
            .take(64)
            .map(|(f, reviewer)| {
                let value = target.filter(|a| a.check == f.check).and_then(|a| {
                    let bytes = self
                        .db
                        .small_object(&v.project, &f.proof, 12 * 1024 * 1024)
                        .ok()?;
                    let report: Report = serde_json::from_slice(&bytes).ok()?;
                    if report.artifact != c.artifact
                        || report.spec != c.spec
                        || report.recipe != a.recipe
                        || report.reviewer.as_ref() != reviewer
                        || report.check != f.check
                        || report.truncated
                        || report.status != 0
                    {
                        return None;
                    }
                    Some(brief(report.stdout.trim(), 64))
                });
                json!({"name":f.check,"proof":f.proof,"passed":f.passed,"reviewer":reviewer,
                "here":available.contains(&f.proof),"reading":value})
            })
            .collect::<Vec<_>>();
        let run = v.reproductions.get(&c.id);
        let comparison = self
            .verify_witness(v, c)
            .err()
            .map(|e| brief(&e.to_string(), 350));
        let findings=run.into_iter().flat_map(|r|r.findings.iter().map(move|f|(r,f)))
            .take(16).map(|(r,f)|json!({
                "id":f.id,"check":f.check,"finder":f.finder,"finder_device":f.finder_device,
                "witness":r.device,"original":f.observation.original,"rerun":f.observation.proof,
                "result":if f.matched(){"matched"}else{match f.observation.result {
                    ObservationResult::Passed=>"passed",
                    ObservationResult::Failed(_)=>"different",
                    ObservationResult::Inconclusive=>"inconclusive"
                }},
                "duplicate_of":f.duplicate_of,"challenge":f.challenge,
                "credited":f.credited() && comparison.is_none()
            })).collect::<Vec<_>>();
        let reviewers = c
            .reviews
            .values()
            .map(|vote| {
                json!({"reviewer":vote.reviewer,"family":brief(&vote.family,96),
            "approve":vote.approve,"blocking":vote.blocking,"weight":vote.weight,
            "reason":brief(&vote.evidence,360)})
            })
            .collect::<Vec<_>>();
        json!({"candidate":c.id,"authors":c.authors,"status":status,"gate":gate,"current":current,
            "verified":verified,"problem":problem,"artifact":c.artifact,"created":c.created,
            "validator":c.validator,"reviews":reviewers,"risk":c.risk,"policy_epoch":c.epoch,
            "checks":checks,"total_checks":c.findings().count(),
            "missing":available.missing(v,c).count(),"target":target.map(Target::description),
            "receipts":c.receipts,"adopted":c.adopted,"findings":findings,
            "witness_needed":v.needs_witness(c),"witness_problem":comparison})
    }

    pub(crate) fn outcome(
        &self,
        project: &str,
        objective: Option<&str>,
        after: Option<&str>,
    ) -> Result<Value> {
        let v = self.access(project)?;
        let o = match objective {
            Some(key) => v.objectives.get(key),
            None => v.objectives.values().max_by_key(|o| (o.created, &o.id)),
        }
        .context("choose an existing project objective")?;
        let policy = self.db.charter(project)?;
        ensure!(
            v.epoch == policy.current().epoch,
            "project permissions changed. Refresh the report"
        );
        let settings = self.settings();
        let route = self.publication_info(&v, policy.current(), &settings);
        let tasks = v
            .tasks
            .values()
            .filter(|t| t.objective == o.id && t.revision == o.revision)
            .collect::<Vec<_>>();
        let offset = if let Some(after) = after {
            1 + tasks
                .iter()
                .position(|t| t.id == after)
                .context("objective changed. Refresh the report")?
        } else {
            0
        };
        let available = workflow::Inputs::local(&self.db, &v)?;
        let problem = goals::problem(&v, o);
        let cancelled = tasks.iter().filter(|t| t.cancelled).count();
        let blocked = goals::cancelled_dependencies(tasks.iter().copied());
        let cancellation = (cancelled > 0 && !v.dismissed.contains(&o.id)).then(|| {
            let independent = tasks.iter().filter(|t| {
                !t.cancelled && t.accepted.is_none() && !blocked.contains(t.id.as_str())
            }).count();
            let next = if problem.is_some() {
                "Revise the objective before work can continue."
            } else if independent > 0 {
                "Revise the objective to update the plan. Independent tasks can continue."
            } else {
                "Revise the objective to replace the cancelled work or change the plan."
            };
            json!({"cancelled":cancelled,"blocked":blocked.len(),"independent_remaining":independent,"next":next})
        });
        let mut rows = vec![];
        let mut next = None;
        let mut referenced = BTreeSet::from([o.id.as_str()]);
        let mut verified = Verified::default();
        let mut held = 0;
        let mut trials = 0u64;
        let mut tokens = 0u64;
        let mut interrupted = 0u64;
        let mut repeats = 0usize;
        for t in tasks.iter().skip(offset).take(PAGE) {
            referenced.insert(&t.id);
            let state = v.state(t, now());
            let chosen = t
                .accepted
                .as_deref()
                .or_else(|| v.winner(&t.id).map(|c| c.id.as_str()));
            let mut history = v
                .candidates
                .values()
                .filter(|c| c.task == t.id)
                .collect::<Vec<_>>();
            let count = history.len();
            history.sort_by_key(|c| {
                std::cmp::Reverse((
                    Some(c.id.as_str()) == chosen,
                    c.round == t.round,
                    v.reproductions.contains_key(&c.id),
                    c.created,
                    &c.id,
                ))
            });
            let mut results = Vec::new();
            for c in history.iter().take(HISTORY) {
                referenced.insert(&c.id);
                if let Some(run) = v.reproductions.get(&c.id) {
                    referenced.insert(&run.event);
                }
                let mut row = self.result_row(&v, t, c, Some(c.id.as_str()) == chosen, &available);
                row["review_basis"] = json!(review_basis(&policy, c.epoch)?);
                if row["verified"] == true {
                    match row["status"].as_str() {
                        Some("verified_proposal") => verified.proposals += 1,
                        Some("integrated") => verified.integrated += 1,
                        Some("accepted_document") => verified.documents += 1,
                        _ => (),
                    }
                }
                if row["problem"].is_string() {
                    held += 1;
                }
                results.push(row);
            }
            let mut attempts = v
                .attempts
                .values()
                .filter(|a| a.task == t.id)
                .collect::<Vec<_>>();
            attempts.sort_by_key(|a| std::cmp::Reverse((a.updated, &a.id)));
            for a in &attempts {
                tokens = tokens
                    .saturating_add(a.usage.input)
                    .saturating_add(a.usage.output);
                interrupted += u64::from(a.suspended);
                trials += 1;
            }
            repeats += attempts
                .iter()
                .filter(|a| a.result.is_some())
                .count()
                .saturating_sub(1);
            let tries=attempts.iter().take(8).map(|a|{
                let agent=v.agents.get(&a.agent);
                json!({"attempt":a.id,"agent":a.agent,"provider":agent.map(|x|&x.provider),
                "model":agent.map(|x|&x.model),"score":a.score,"suspended":a.suspended,"failure":a.failure.as_ref().map(|s|brief(s,250)),
                "checkpoint":a.checkpoint.as_ref().map(|s|brief(s,250)),"result":a.result})
            }).collect::<Vec<_>>();
            let lost_dependency = blocked.contains(t.id.as_str());
            let closed = matches!(
                state,
                State::Completed | State::Cancelled | State::Superseded
            ) || lost_dependency
                || problem.is_some();
            let question = if closed {
                None
            } else {
                t.question.as_ref().map(|s| brief(s, 500))
            };
            let resume = if closed {
                None
            } else {
                v.recovery(t).map(|a| &a.id)
            };
            let guidance = if let Some(problem) = problem.filter(|_| {
                !matches!(
                    state,
                    State::Completed | State::Cancelled | State::Superseded
                )
            }) {
                problem
            } else if lost_dependency {
                "A prerequisite was cancelled. Revise the objective to replace it or change the plan."
            } else {
                instruction(state, resume.is_some())
            };
            rows.push(
                json!({"task":t.id,"title":brief(&t.work.title,350),"state":state,
                "question":question,
                "next":guidance,"depends":t.work.depends,
                "resumable":resume,"attempts":tries,
                "results":results,"total_results":count}),
            );
            if offset + rows.len() < tasks.len() {
                next = Some(t.id.as_str())
            } else {
                next = None
            }
        }
        let notes=v.note_order.iter().rev().filter_map(|id|{
            let n=v.knowledge.get(id)?;
            if !n.links.iter().any(|key|referenced.contains(key.as_str())){return None}
            Some(json!({"id":id,"title":brief(&n.title,200),"text":brief(&n.text,550),
                "current":v.decision_limit(n).is_none(),"evidence":n.evidence.iter().take(8).collect::<Vec<_>>() }))
        }).take(8).collect::<Vec<_>>();
        let outcome = if v.dismissed.contains(&o.id) {
            "dismissed"
        } else if problem.is_some() {
            "needs_direction"
        } else if cancelled > 0 {
            "incomplete"
        } else if offset != 0 || next.is_some() {
            "paged"
        } else if rows.is_empty() {
            "planning"
        } else if held > 0 {
            "evidence_needed"
        } else if tasks
            .iter()
            .any(|t| t.accepted.is_none() && t.question.is_some())
        {
            "needs_direction"
        } else if let Some(status) = verified.summary(tasks.len()) {
            status
        } else if v.paused {
            "paused"
        } else {
            "in_progress"
        };
        let mut accounts = Map::new();
        let mut local_limits = vec![];
        let sampled_at = now();
        for b in settings
            .bindings
            .values()
            .filter(|b| b.projects.contains(project))
        {
            if let Some(account) = b.payment.account()
                && let std::collections::btree_map::Entry::Vacant(slot) =
                    accounts.entry(account.to_owned())
            {
                let entry = self.db.allowance(account)?;
                let budget = providers::LocalBudget::read(
                    &entry,
                    account,
                    b.endpoint.kind(),
                    &b.payment,
                    sampled_at,
                );
                let pending = entry
                    .outstanding
                    .values()
                    .fold(0u64, |sum, e| sum.saturating_add(e.micros));
                local_limits.push(json!({"provider":b.endpoint.kind(),"cap_micros":entry.cap_micros,
                    "billed_micros":entry.billed_micros,"held_micros":pending,"open":entry.outstanding.len(),
                    "start":entry.start,"reset":entry.reset,"estimated":entry.estimated,
                    "authorized":budget.authorized,"expires":budget.expires,
                    "remaining":budget.routine.units,"directed":budget.directed.units}));
                slot.insert(entry);
            }
        }
        let planning_hold = if outcome == "planning" {
            self.planning_hold(&v, policy.current(), &settings, &accounts, &o.id)?
        } else {
            None
        };
        // Avoid sending project details after a revocation during a long read.
        let current = self.db.charter(project)?;
        current.current().grant(&self.db.identity().id(), now())?;
        ensure!(
            current.current().epoch == v.epoch,
            "project permissions changed. Refresh the report"
        );
        let baseline = self.baseline(&v)?;
        let reading = v
            .goals
            .get(&o.id)
            .and_then(|g| g.target.as_ref())
            .and_then(|target| baseline.as_ref()?.reading(target));
        Ok(
            json!({"project":v.project,"objective":o.id,"revision":o.revision,"title":brief(&o.title,900),
            "origin":v.origins.get(&o.id),"maintenance":v.maintenance.get(&o.id),
            "snapshot":digest(&v),"checked_at":now(),"status":outcome,"deployment":"unobserved",
            "paused":v.paused,"problem":problem,"cancellation":cancellation,"planning_hold":planning_hold,"publication":route["route"],
            "total_tasks":tasks.len(),"tasks":rows,"offset":offset,"after":after,"next":next,"decisions":notes,
            "page_counts":{"attempts":trials,"suspensions":interrupted,"additional_proposals":repeats,
                "implementation_tokens":tokens,"verified_proposals":verified.proposals,
                "integrated":verified.integrated,"accepted_documents":verified.documents},
            "local_allowances":local_limits,"local_baseline":reading}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[test]
    fn public_review_requirements_cannot_be_assigned_to_older_work() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("db"), Identity::generate())?;
        let project = db.create(kithrail_project::example()?.0)?;
        let who = db.identity().id();
        let rt = Runtime::new(db, root.path().into(), None)?;
        let original = rt.db.charter(&project)?.current().epoch;
        rt.db.append(&project, Action::Pause { paused: true })?;
        let proposal = || crate::independence::ReviewGroups::Independent {
            groups: vec![vec![who.clone()]],
            exclude: vec![],
        };
        let preview = rt.review_groups(&project, Some(proposal()), None)?;
        rt.review_groups(
            &project,
            Some(proposal()),
            Some(preview["approval"].as_str().unwrap().into()),
        )?;
        let charter = rt.db.charter(&project)?;
        assert_eq!(review_basis(&charter, original)?, "agents");
        assert_eq!(
            review_basis(&charter, charter.current().epoch)?,
            "operators"
        );
        assert!(review_basis(&charter, 0).is_err());
        assert!(review_basis(&charter, u64::MAX).is_err());
        Ok(())
    }

    #[test]
    fn pages_identify_the_same_signed_view_and_reject_an_old_revision_cursor() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("db"), Identity::generate())?;
        let project = db.create(kithrail_project::example()?.0)?;
        let rt = Runtime::new(db, root.path().into(), None)?;
        let objective = |revision| Action::Objective {
            id: "timetable".into(),
            revision,
            title: format!("Verify timetable revision {revision}"),
            priority: Priority::Directed,
        };
        rt.event(&project, objective(1))?;
        rt.event(
            &project,
            Action::Plan {
                objective: "timetable".into(),
                revision: 1,
                tasks: (0..=PAGE)
                    .map(|i| Work {
                        key: format!("station{i}"),
                        title: format!("Check station {i}"),
                        domain: "code".into(),
                        criteria: vec!["Preserve the destination".into()],
                        depends: vec![],
                        risk: Risk::Routine,
                        needs: Needs::default(),
                    })
                    .collect(),
            },
        )?;
        let report = |after| rt.outcome(&project, Some("timetable"), after);
        let first = report(None)?;
        let cursor = first["next"].as_str().context("missing next page")?;
        let last = report(Some(cursor))?;
        assert_eq!(first["status"], "paged");
        assert_eq!(first["offset"], 0);
        assert_eq!(first["tasks"].as_array().unwrap().len(), PAGE);
        assert_eq!(last["offset"], PAGE);
        assert_eq!(last["tasks"].as_array().unwrap().len(), 1);
        assert!(last["next"].is_null());
        assert_eq!(first["snapshot"], last["snapshot"]);
        let final_task = last["tasks"][0]["task"].as_str().unwrap().to_owned();
        rt.event(
            &project,
            Action::Cancel {
                task: final_task,
                round: 0,
            },
        )?;
        let changed = report(None)?;
        assert_eq!(changed["status"], "incomplete");
        assert_eq!(changed["cancellation"]["cancelled"], 1);
        assert_eq!(changed["cancellation"]["independent_remaining"], PAGE);
        assert_eq!(
            report(Some(cursor))?["cancellation"],
            changed["cancellation"]
        );
        rt.event(&project, objective(2))?;
        assert!(report(Some(cursor)).is_err());
        assert_ne!(first["snapshot"], report(None)?["snapshot"]);
        assert!(report(None)?["cancellation"].is_null());
        Ok(())
    }

    #[test]
    fn cancellation_reaches_only_the_unfinished_dependency_chain_after_replay() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("db"), Identity::generate())?;
        let project = db.create(kithrail_project::example()?.0)?;
        let rt = Runtime::new(db, root.path().into(), None)?;
        let objective = |revision| Action::Objective {
            id: "timetable".into(),
            revision,
            title: format!("Check timetable revision {revision}"),
            priority: Priority::Directed,
        };
        rt.event(&project, objective(1))?;
        rt.event(
            &project,
            Action::Plan {
                objective: "timetable".into(),
                revision: 1,
                tasks: [
                    ("line", vec![]),
                    ("stops", vec!["line"]),
                    ("times", vec!["line", "stops"]),
                    ("map", vec!["stops"]),
                    ("key", vec![]),
                ]
                .into_iter()
                .map(|(key, depends)| Work {
                    key: key.into(),
                    title: format!("Check the {key}"),
                    domain: "code".into(),
                    criteria: vec!["Keep existing routes".into()],
                    depends: depends.into_iter().map(String::from).collect(),
                    risk: Risk::Routine,
                    needs: Needs::default(),
                })
                .collect(),
            },
        )?;
        let id = |key: &str| task_id("timetable", 1, key);
        for key in ["line", "map"] {
            rt.event(
                &project,
                Action::Question {
                    task: id(key),
                    round: 0,
                    text: format!("Which {key} should we check?"),
                },
            )?;
        }
        rt.event(
            &project,
            Action::Cancel {
                task: id("line"),
                round: 0,
            },
        )?;
        rt.db.rebuild(&project)?;
        let v = rt.db.view(&project)?;
        assert!(v.tasks[&id("line")].question.is_some());
        assert!(v.tasks[&id("map")].question.is_some());
        assert_eq!(v.state(&v.tasks[&id("key")], now()), State::Ready);
        let report = rt.outcome(&project, Some("timetable"), None)?;
        assert_eq!(report["status"], "incomplete");
        let cancelled = &report["cancellation"];
        assert_eq!(cancelled["cancelled"], 1);
        assert_eq!(cancelled["blocked"], 3);
        assert_eq!(cancelled["independent_remaining"], 1);
        assert!(cancelled["next"].as_str().unwrap().contains("Independent"));
        let blocked = BTreeSet::from([id("map"), id("stops"), id("times")]);
        for row in report["tasks"].as_array().unwrap() {
            assert!(row["question"].is_null());
            if blocked.contains(row["task"].as_str().unwrap()) {
                assert_eq!(row["state"], "blocked");
                assert!(
                    row["next"]
                        .as_str()
                        .unwrap()
                        .contains("prerequisite was cancelled")
                );
            }
        }
        assert_eq!(
            rt.recap(Some(&project), true, None, None)?["items"][0]["phase"],
            "incomplete"
        );
        assert_eq!(
            rt.dashboard(Some(&project))?["cancelled_dependencies"],
            json!(blocked)
        );
        rt.event(&project, objective(2))?;
        assert!(rt.dashboard(Some(&project))?["cancelled_dependencies"].is_null());
        assert!(rt.outcome(&project, Some("timetable"), None)?["cancellation"].is_null());
        Ok(())
    }

    #[test]
    fn a_pair_of_proposals_is_not_combined_evidence() {
        let mut result = Verified::default();
        assert_eq!(result.summary(0), None);
        result.proposals = 1;
        assert_eq!(result.summary(2), None);
        result.proposals = 2;
        assert_eq!(result.summary(2), Some("separate_proposals"));
        result.proposals = 1;
        result.integrated = 1;
        assert_eq!(result.summary(2), Some("verified_proposal"));
        result.proposals = 0;
        result.documents = 1;
        assert_eq!(result.summary(2), Some("integrated"));
        result.integrated = 0;
        assert_eq!(result.summary(1), Some("accepted_document"));
    }
}
