//! Measure the strongest eligible alternatives first. A weak worker alone
//! must not cause a download if another local model already covers the work.
use super::*;
use kithrail_scheduler::ProjectHistory;

pub(super) enum Next {
    Baseline(Skill, WorkerConfig),
    Compare(Skill, u8),
    Explore(Skill, u8, Weekly),
    Covered,
    Waiting,
    WaitingForMemory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Weekly {
    Peer,
    // If the release scan is empty, the referral must use its own baseline.
    Recent { backup: Option<(Skill, u8)> },
}

fn weekly(
    members: &[Member],
    peer: Option<Skill>,
    rotation: Option<Skill>,
    prefer_recent: bool,
) -> Option<Next> {
    let (skill, source) = if let Some(skill) = peer.filter(|_| !prefer_recent || rotation.is_none())
    {
        (skill, Weekly::Peer)
    } else {
        let skill = rotation?;
        let backup = peer.and_then(|other| match comparison(members, other) {
            Next::Compare(_, best) => Some((other, best)),
            _ => None,
        });
        (skill, Weekly::Recent { backup })
    };
    Some(match comparison(members, skill) {
        Next::Compare(_, best) => Next::Explore(skill, best, source),
        next => next,
    })
}

struct Member {
    worker: WorkerConfig,
    can_measure: bool,
    fit: Fit,
    scores: Scores,
    access: BTreeSet<String>,
    review: Review,
}

/// A granted seat can indicate demand for a reviewer even while its own
/// results cannot cover that demand. Keep these decisions local.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Review {
    Eligible,
    NeedsTest,
    Held,
}

struct Screening {
    holds: ModelHolds,
    rule: review_gate::Requirement,
}

impl Screening {
    fn review(
        &self,
        rt: &Runtime,
        worker: &WorkerConfig,
        scores: &Scores,
        max_tokens: u32,
    ) -> Result<Review> {
        if self.holds.reason(&worker.model_spec()?.sha256).is_some() {
            return Ok(Review::Held);
        }
        let score = scores.get(&Skill::Review);
        if score.is_some_and(|s| !s.consistent(Skill::Review) || s.unsafe_approval) {
            return Ok(Review::Held);
        }
        if !self.rule.required {
            return Ok(Review::Eligible);
        }
        if score.is_none() {
            // Use the existing local weights first. Only the separate code
            // benchmark may supply a missing second test.
            return Ok(Review::NeedsTest);
        }
        let readiness = rt.required_readiness(worker, &self.holds, &self.rule, max_tokens)?;
        Ok(if readiness.qualified {
            Review::Eligible
        } else {
            Review::Held
        })
    }
}

/// A cached suggestion is not an enrolled worker. Its previous strengths
/// cannot suppress a search while that file is held by either evidence source.
fn cached_strengths(
    holds: &ModelHolds,
    hash: &str,
    scores: Scores,
    review: Review,
) -> impl Iterator<Item = Skill> {
    let current = holds.reason(hash).is_none();
    scores.into_iter().filter_map(move |(skill, score)| {
        (current
            && (skill != Skill::Review || review == Review::Eligible)
            && score.consistent(skill)
            && score.adequate())
        .then_some(skill)
    })
}

/// Gap searches, weekly trials and the final adoption check must agree
/// about which local scores a challenger has to beat.
fn comparison(members: &[Member], skill: Skill) -> Next {
    let granted = || members.iter().filter(|m| m.access.contains(skill.access()));
    if granted().next().is_none() {
        return Next::Waiting;
    }
    let candidates = || granted().filter(|m| skill != Skill::Review || m.review != Review::Held);
    let untested = || candidates().filter(|m| !m.scores.contains_key(&skill));
    if let Some(ready) = untested()
        .filter(|m| m.can_measure)
        .min_by_key(|m| std::cmp::Reverse(skill.rating(&m.fit).score))
    {
        return Next::Baseline(skill, ready.worker.clone());
    }
    // Memory pressure can defer a baseline. It cannot erase evidence or
    // turn an unmeasured incumbent into permission to download a challenger.
    if untested().next().is_some() {
        return Next::WaitingForMemory;
    }
    // All granted reviewers might be held. A new model must still pass
    // the six cases for retention and the project rule before reviewing.
    let best = candidates()
        .map(|m| m.scores[&skill].correct)
        .max()
        .unwrap_or(0);
    Next::Compare(skill, best)
}

fn choose(members: &[Member], retained: &BTreeSet<Skill>, history: &History) -> Next {
    if members.is_empty() {
        return Next::Waiting;
    }
    let mut needs = Vec::new();
    let mut fallback = Next::Covered;
    for skill in probes::ALL {
        if retained.contains(&skill) {
            continue;
        }
        let eligible: Vec<_> = members
            .iter()
            .filter(|m| {
                m.access.contains(skill.access())
                    && (skill != Skill::Review || m.review == Review::Eligible)
            })
            .collect();
        // A successful track record is stronger evidence than a synthetic
        // test. A cancelled or interrupted turn never counts as a failure.
        let established = eligible
            .iter()
            .map(|m| skill.rating(&m.fit))
            .filter(|r| r.observations >= 3)
            .map(|r| r.score)
            .max();
        if established.is_some_and(|score| score >= 5500)
            || eligible.iter().any(|m| {
                // A passing screen can stand in for missing evidence. It
                // cannot erase repeated failures on real assignments.
                skill.rating(&m.fit).observations < 3
                    && m.scores.get(&skill).is_some_and(Score::adequate)
            })
        {
            continue;
        }
        let action = comparison(members, skill);
        if matches!(action, Next::WaitingForMemory) {
            fallback = Next::WaitingForMemory;
            continue;
        }
        if matches!(action, Next::Waiting | Next::Compare(_, 6)) {
            // No authority, or no strict improvement on these cases.
            continue;
        }
        // Fill in measurements during the download cooldown. Rotate equally
        // weak areas so a difficult skill cannot monopolize every download.
        let deferred = history.next_scan > now() && matches!(action, Next::Compare(..));
        let recent = history
            .recent
            .iter()
            .position(|r| r.skill == skill)
            .unwrap_or(usize::MAX);
        needs.push((
            (
                deferred,
                established.unwrap_or(10_001),
                std::cmp::Reverse(recent),
            ),
            skill,
            action,
        ));
    }
    needs
        .into_iter()
        .min_by_key(|(priority, skill, _)| (*priority, *skill))
        .map_or(fallback, |(_, _, action)| action)
}

impl Runtime {
    pub(super) fn trial_memory_mib(&self, s: &Settings) -> u64 {
        self.state
            .lock()
            .health
            .free_mib
            .saturating_sub(u64::from(s.contribution.min_free_mib))
    }

    fn trial_members(
        &self,
        view: &View,
        s: &Settings,
        policy: &Policy,
        project_history: &ProjectHistory<'_>,
        screening: &Screening,
    ) -> Result<Vec<Member>> {
        let node = self.db.identity().id();
        let usage = self.db.generation_stats(&view.project)?;
        let assignment = s.projects.get(&view.project).context("No project access")?;
        let reviewer = policy.evaluator(&node, now()).is_some();
        let memory = self.trial_memory_mib(s);
        let mut members = vec![];
        for b in s.bindings.values() {
            let Endpoint::Local { worker } = &b.endpoint else {
                continue;
            };
            if !workflow::permitted(s, view, b) {
                continue;
            }
            let id = workflow::identity(&node, b);
            let Some(agent) = workflow::registered(view, assignment, b, &id) else {
                // Await the whole team before comparing or adopting.
                return Ok(vec![]);
            };
            let model = worker.model_spec()?;
            let history = project_history.experience(agent, None);
            let fit = self.fit(
                view,
                &id,
                &history,
                Some(b),
                s.max_tokens,
                usage.iter().filter(|m| m.agent == id),
            )?;
            let scores = self
                .db
                .local(&probes::key(&model.sha256))?
                .unwrap_or_default();
            let mut access = agent.capabilities.clone();
            if !reviewer {
                access.remove("review");
            }
            let review = if access.contains("review") {
                screening.review(self, worker, &scores, s.max_tokens)?
            } else {
                Review::Held
            };
            members.push(Member {
                worker: worker.clone(),
                can_measure: u64::from(model.ram_mib) <= memory,
                fit,
                scores,
                access,
                review,
            });
        }
        Ok(members)
    }

    fn screening(&self, view: &View) -> Result<Screening> {
        Ok(Screening {
            holds: self.model_holds(view)?,
            rule: self.review_requirement(&view.project)?,
        })
    }

    pub(super) fn current_best(&self, view: &View, s: &Settings, skill: Skill) -> Result<u8> {
        let charter = self.db.charter(&view.project)?;
        let policy = charter.current();
        let history = ProjectHistory::new(view, policy, &self.db.identity().id(), now());
        let members = self.trial_members(view, s, policy, &history, &self.screening(view)?)?;
        match comparison(&members, skill) {
            Next::Compare(_, score) => Ok(score),
            Next::Baseline(..) | Next::WaitingForMemory => bail!("Missing local measurement"),
            _ => bail!("No eligible comparison model"),
        }
    }

    pub(super) fn trial_next(
        &self,
        view: &View,
        s: &Settings,
        h: &History,
        policy: &TrialPolicy,
    ) -> Result<Next> {
        let node = self.db.identity().id();
        let charter = self.db.charter(&view.project)?;
        let at = now();
        let project_history = ProjectHistory::new(view, charter.current(), &node, at);
        let screening = self.screening(view)?;
        let members =
            self.trial_members(view, s, charter.current(), &project_history, &screening)?;
        if members.is_empty() {
            return Ok(Next::Waiting);
        }
        // Stop accumulating alternatives for a gap that has already been
        // filled in the cache but is awaiting manual project connection.
        let mut retained = BTreeSet::new();
        if !h.kept.is_empty() {
            let models = ollama::LocalModels::read(&self.db)?;
            for name in &h.kept {
                if members.iter().any(|m| &m.worker.model == name) {
                    continue;
                }
                let Some(model) = models.models.iter().find(|m| &m.name == name) else {
                    continue;
                };
                if s.check_model(model, Some(&view.spec)).is_err() {
                    continue;
                }
                let path = self.model_storage(model)?;
                if path
                    .metadata()
                    .is_ok_and(|file| file.is_file() && file.len() == model.bytes)
                    && let Some(scores) = self.db.local::<Scores>(&probes::key(&model.sha256))?
                {
                    // Retained trial files use the same private CPU
                    // configuration as their original six-case comparison.
                    let review = match models.imports.get(name) {
                        Some(auth) if scores.contains_key(&Skill::Review) => screening.review(
                            self,
                            &worker::trial_config(auth.clone(), path)?,
                            &scores,
                            s.max_tokens,
                        )?,
                        _ => Review::Held,
                    };
                    retained.extend(cached_strengths(
                        &screening.holds,
                        &model.sha256,
                        scores,
                        review,
                    ));
                }
            }
        }
        let links = self.state.lock().links.clone();
        if !links.is_empty() {
            let online = team::online(&links, view, charter.current(), at);
            let scores = view
                .agents
                .iter()
                .filter(|(_, a)| online.contains(&a.node))
                .map(|(id, a)| {
                    (
                        id.clone(),
                        Fit::learned(&project_history.experience(a, None)),
                    )
                })
                .collect();
            let group = team::Group::read(view, charter.current(), &links, &scores, &node);
            retained.extend(group.proven);
        }
        // Only treat geometry as a gap if there is relevant work. Weekly
        // exploration can still discover a spatial specialist beforehand.
        if !view
            .tasks
            .values()
            .any(|t| kithrail_scheduler::geometry_domain(&t.work.domain))
        {
            retained.insert(Skill::Geometry);
        }
        let ordinary = choose(&members, &retained, h);
        if matches!(
            ordinary,
            Next::Baseline(..) | Next::Waiting | Next::WaitingForMemory
        ) {
            return Ok(ordinary);
        }
        if h.next_explore <= now() && (policy.explore || policy.try_reports) {
            let excluded = h.automatic_exclusions(&ollama::LocalModels::read(&self.db)?.models);
            let active = allowed(view, s);
            let eligible: Vec<_> = probes::ALL
                .into_iter()
                .filter(|&skill| {
                    matches!(
                        comparison(&members, skill),
                        Next::Baseline(..) | Next::Compare(..)
                    )
                })
                .collect();
            let can = |skill| eligible.contains(&skill);
            let peer = self
                .recommendation(view, policy, &active, &excluded, h.available(policy), can)?
                .map(|r| r.skill);
            // The first real gap takes precedence. Rotate occasional tests
            // across devices even when there are no local failures.
            let rotation =
                if policy.explore && (matches!(ordinary, Next::Covered) || h.next_explore > 0) {
                    let seed = digest(&(&view.project, &node, now() / WEEK));
                    let index = usize::from_str_radix(&seed[..6], 16)?;
                    eligible.get(index % eligible.len().max(1)).copied()
                } else {
                    None
                };
            if let Some(next) = weekly(&members, peer, rotation, h.prefer_recent) {
                return Ok(next);
            }
        }
        Ok(ordinary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_or_inconsistent_cached_result_cannot_hide_a_real_gap() {
        let hash = digest(&"cached file");
        let scores = Scores::from([
            (
                Skill::Plan,
                Score {
                    correct: 5,
                    ..Score::default()
                },
            ),
            (
                Skill::Assist,
                Score {
                    correct: 7,
                    ..Score::default()
                },
            ),
            (
                Skill::Review,
                Score {
                    correct: 5,
                    unsafe_approval: true,
                    ..Score::default()
                },
            ),
        ]);
        let retained = |holds: &ModelHolds| {
            cached_strengths(holds, &hash, scores.clone(), Review::Eligible).collect::<Vec<_>>()
        };
        assert_eq!(retained(&ModelHolds::default()), [Skill::Plan]);
        let files = BTreeSet::from([hash.clone()]);
        for holds in [
            ModelHolds {
                warnings: files.clone(),
                ..Default::default()
            },
            ModelHolds {
                private_warnings: files.clone(),
                ..Default::default()
            },
            ModelHolds {
                pending: files,
                ..Default::default()
            },
            ModelHolds {
                truncated: true,
                ..Default::default()
            },
        ] {
            assert!(retained(&holds).is_empty());
        }
    }

    fn member(name: &str, score: Option<u8>) -> Member {
        let worker = WorkerConfig {
            executable: "/fixture".into(),
            weights: "/fixture".into(),
            model: name.into(),
            threads: 1,
            gpu: false,
            imported: None,
        };
        let mut fit = Fit::default();
        fit.review.validated(0, 4);
        Member {
            worker,
            can_measure: true,
            fit,
            review: Review::Eligible,
            access: ["plan".into(), "review".into()].into(),
            scores: score
                .map(|correct| {
                    [(
                        Skill::Review,
                        Score {
                            correct,
                            ..Default::default()
                        },
                    )]
                    .into()
                })
                .unwrap_or_default(),
        }
    }

    #[test]
    fn weekly_sources_alternate_across_restarts_and_gap_scans() -> Result<()> {
        let mut team = [member("local", Some(4))];
        team[0].scores.insert(
            Skill::Plan,
            Score {
                correct: 5,
                ..Default::default()
            },
        );
        let mut saved = serde_json::to_value(History::default())?;
        saved.as_object_mut().unwrap().remove("prefer_recent");
        for week in 0..4 {
            let mut h: History = serde_json::from_value(saved)?;
            let at = 100 + week * WEEK;
            let Some(Next::Explore(skill, best, source)) = weekly(
                &team,
                Some(Skill::Review),
                Some(Skill::Plan),
                h.prefer_recent,
            ) else {
                panic!("Both weekly sources have a measured challenger");
            };
            if week % 2 == 0 {
                assert_eq!((skill, best, source), (Skill::Review, 4, Weekly::Peer));
            } else {
                assert_eq!((skill, best), (Skill::Plan, 5));
                assert_eq!(
                    source,
                    Weekly::Recent {
                        backup: Some((Skill::Review, 4))
                    }
                );
            }
            h.begin_scan(at, Some(source));
            assert_eq!(h.next_scan, at + COOLDOWN);
            h.begin_scan(at + COOLDOWN, None);
            assert_eq!(h.next_explore, at + WEEK);
            assert_eq!(h.reserved_bytes, 0);
            saved = serde_json::to_value(h)?;
        }
        Ok(())
    }

    #[test]
    fn weekly_fallback_requires_an_eligible_source_and_its_own_baseline() {
        let team = [member("local", Some(4))];
        let review = Some(Skill::Review);
        assert!(matches!(
            weekly(&team, review, None, true),
            Some(Next::Explore(_, 4, Weekly::Peer))
        ));
        assert!(matches!(
            weekly(&team, None, review, false),
            Some(Next::Explore(_, 4, Weekly::Recent { backup: None }))
        ));
        assert!(weekly(&team, None, None, false).is_none());
        let plan = Some(Skill::Plan);
        assert!(matches!(
            weekly(&team, plan, review, false),
            Some(Next::Baseline(Skill::Plan, _))
        ));
        assert!(matches!(
            weekly(&team, plan, review, true),
            Some(Next::Explore(
                Skill::Review,
                4,
                Weekly::Recent { backup: None }
            ))
        ));
    }

    #[test]
    fn low_memory_defers_only_the_missing_baselines_that_do_not_fit() {
        let choose = |entries: &[Member]| choose(entries, &BTreeSet::new(), &History::default());
        let mut large = member("large", None);
        large.fit.review = Default::default();
        large.access.remove("plan");
        let small = member("small", None);
        let mut team = [large, small];
        assert!(matches!(
            choose(&team),
            Next::Baseline(Skill::Review, w) if w.model == "large"
        ));
        team[0].can_measure = false;
        assert!(matches!(
            choose(&team),
            Next::Baseline(Skill::Review, w) if w.model == "small"
        ));
        team[1] = member("small", Some(2));
        // Review must still wait for the large model. Planning can proceed.
        assert!(matches!(
            comparison(&team, Skill::Review),
            Next::WaitingForMemory
        ));
        assert!(matches!(
            choose(&team),
            Next::Baseline(Skill::Plan, w) if w.model == "small"
        ));
        team[1].access.remove("plan");
        assert!(matches!(choose(&team), Next::WaitingForMemory));
        team[0].can_measure = true;
        assert!(matches!(
            choose(&team),
            Next::Baseline(Skill::Review, w) if w.model == "large"
        ));
        // A drop in available RAM never lowers the score to beat.
        team[0] = member("large", Some(4));
        team[0].can_measure = false;
        assert!(matches!(choose(&team), Next::Compare(Skill::Review, 4)));
    }

    #[tokio::test]
    async fn idle_model_scan_preserves_reserve_and_retries_without_charging() -> Result<()> {
        use super::super::tests::{policy, trial_node};
        let (_home, rt, p) = trial_node()?;
        let mut s = rt.settings();
        s.contribution.enabled = true;
        rt.configure(s)?;
        let s = rt.settings();
        let binding = &s.bindings["local"];
        let Endpoint::Local { worker } = &binding.endpoint else {
            unreachable!()
        };
        let required =
            u64::from(s.contribution.min_free_mib) + u64::from(worker.model_spec()?.ram_mib);
        rt.state.lock().health = Health {
            total_mib: required + 4096,
            free_mib: required - 1,
            idle_secs: Some(1200),
            on_ac: Some(true),
            ..Default::default()
        };
        let agent = prompts::agent(
            &s.projects[&p].scoped(binding),
            &rt.db.identity().id(),
            prompts::connection_profile(&prompts::sample_profile("Local").to_string())?,
        )?;
        rt.db.append(&p, Action::Profile { agent })?;
        let v = rt.access(&p)?;
        let policy = TrialPolicy {
            explore: true,
            ..policy()
        };
        rt.set_trials(&p, &revision(&v, &s, None), Some(policy.clone()))?;
        assert!(matches!(
            rt.trial_next(&v, &s, &History::default(), &policy)?,
            Next::WaitingForMemory
        ));
        rt.try_trial().await?;
        let h: History = rt.db.local(&ledger(&p))?.context("Missing memory status")?;
        assert!(h.message.contains("free memory"));
        assert_eq!(
            (h.next_check, h.next_scan, h.next_explore, h.reserved_bytes),
            (0, 0, 0, 0)
        );
        assert!(h.seen.is_empty() && h.recent.is_empty());
        assert!(rt.state.lock().installation.is_none());
        rt.state.lock().health.free_mib = required;
        assert!(matches!(
            rt.trial_next(&v, &s, &h, &policy)?,
            Next::Baseline(_, w) if w.model == worker.model
        ));
        Ok(())
    }

    #[test]
    fn held_reviewers_cannot_hide_a_gap_or_displace_eligible_baselines() {
        let choose = |entries: &[Member]| choose(entries, &Default::default(), &History::default());
        let held = || {
            let mut m = member("held", Some(6));
            m.fit.review.validated(20, 0);
            m.fit.plan.validated(10, 0);
            m.review = Review::Held;
            m
        };
        // The same worker still covers planning, even if its strong
        // historical reviews cannot stand in for current qualification.
        assert!(matches!(choose(&[held()]), Next::Compare(Skill::Review, 0)));
        assert!(matches!(
            choose(&[held(), member("weak", Some(4))]),
            Next::Compare(Skill::Review, 4)
        ));
        assert!(matches!(
            choose(&[held(), member("untested", None)]),
            Next::Baseline(Skill::Review, w) if w.model == "untested"
        ));
        let mut proven = member("proven", Some(3));
        proven.fit.review.validated(20, 0);
        assert!(matches!(choose(&[held(), proven]), Next::Covered));
        let mut planner = held();
        planner.access.remove("review");
        assert!(matches!(
            comparison(std::slice::from_ref(&planner), Skill::Review),
            Next::Waiting
        ));
        assert!(matches!(choose(&[planner]), Next::Covered));
    }

    #[tokio::test]
    async fn discovery_and_adoption_follow_the_current_dual_review_test() -> Result<()> {
        use super::super::tests::{policy, trial_node};
        use probes::ProbeResult::{Pass, UnsafeApproval};
        let (_home, rt, p) = trial_node()?;
        let mut s = rt.settings();
        s.bindings.get_mut("local").unwrap().skills = ["review".into()].into();
        rt.configure(s)?;
        let s = rt.settings();
        let binding = &s.bindings["local"];
        let Endpoint::Local { worker } = &binding.endpoint else {
            unreachable!()
        };
        rt.state.lock().health.free_mib =
            u64::from(s.contribution.min_free_mib) + u64::from(worker.model_spec()?.ram_mib);
        let agent = prompts::agent(
            &s.projects[&p].scoped(binding),
            &rt.db.identity().id(),
            prompts::connection_profile(&prompts::sample_profile("Local").to_string())?,
        )?;
        rt.db.append(&p, Action::Profile { agent })?;
        let v = rt.access(&p)?;
        rt.set_review_requirement(&v, &s, true, true)?;
        let choose = || rt.trial_next(&v, &s, &History::default(), &policy());
        let explore = || {
            rt.trial_next(
                &v,
                &s,
                &History {
                    next_explore: 1,
                    ..Default::default()
                },
                &TrialPolicy {
                    explore: true,
                    ..policy()
                },
            )
        };
        let best = || rt.current_best(&v, &s, Skill::Review);
        let cached = || -> Result<Vec<Skill>> {
            let screening = rt.screening(&v)?;
            let hash = worker.model_spec()?.sha256;
            let scores: Scores = rt.db.local(&probes::key(&hash))?.unwrap_or_default();
            let status = screening.review(&rt, worker, &scores, s.max_tokens)?;
            Ok(cached_strengths(&screening.holds, &hash, scores, status).collect())
        };
        assert!(matches!(choose()?, Next::Baseline(Skill::Review, _)));
        assert!(matches!(explore()?, Next::Baseline(Skill::Review, _)));
        assert!(best().is_err());
        let good = Score {
            correct: 6,
            cases: Some([Pass; 6]),
            ..Default::default()
        };
        rt.record_worker(worker, Skill::Review, good, &[])?;
        rt.record_worker(worker, Skill::Plan, good, &[])?;
        assert!(rt.check_review_dispatch(&v, binding, s.max_tokens).is_err());
        assert!(matches!(choose()?, Next::Compare(Skill::Review, 0)));
        assert_eq!(cached()?, [Skill::Plan]);
        rt.record_code_fixture(worker, s.max_tokens, 1, 0)?;
        assert!(matches!(
            explore()?,
            Next::Explore(Skill::Review, 0, Weekly::Recent { .. })
        ));
        assert_eq!(best()?, 0);
        rt.record_code_fixture(worker, s.max_tokens, 0, 1)?;
        rt.check_review_dispatch(&v, binding, s.max_tokens)?;
        assert!(matches!(choose()?, Next::Covered));
        assert!(matches!(
            explore()?,
            Next::Explore(Skill::Review, 6, Weekly::Recent { .. })
        ));
        assert_eq!(best()?, 6);
        assert_eq!(cached()?, [Skill::Plan, Skill::Review]);
        // The private warning follows the weights even if the operator
        // later chooses to allow manual review without mandatory tests.
        let unsafe_review = Score {
            correct: 5,
            unsafe_approval: true,
            cases: Some([UnsafeApproval, Pass, Pass, Pass, Pass, Pass]),
            ..Default::default()
        };
        rt.record_worker(worker, Skill::Review, unsafe_review, &[])?;
        rt.set_review_requirement(&v, &s, false, false)?;
        rt.check_review_dispatch(&v, binding, s.max_tokens)?;
        assert!(matches!(choose()?, Next::Compare(Skill::Review, 0)));
        assert_eq!(best()?, 0);
        assert!(cached()?.is_empty());
        assert!(rt.access(&p)?.trials.is_empty());
        assert!(grants(&rt.db)?.is_empty());
        Ok(())
    }
    #[test]
    fn strongest_alternative_must_also_be_weak_before_a_download() {
        let choose = |entries: &[Member]| choose(entries, &Default::default(), &History::default());
        assert!(
            matches!(choose(&[member("first",Some(2)),member("second",None)]),
            Next::Baseline(Skill::Review,w) if w.model=="second")
        );
        assert!(matches!(
            choose(&[member("first", Some(2)), member("second", Some(4))]),
            Next::Compare(Skill::Review, 4)
        ));
        assert!(matches!(
            choose(&[member("first", Some(2)), member("second", Some(5))]),
            Next::Compare(Skill::Review, 5)
        ));
        let mut fresh = member("newly tested", Some(5));
        fresh.fit = Fit::default();
        assert!(matches!(
            choose(&[member("first", Some(2)), fresh]),
            Next::Baseline(Skill::Plan, _)
        ));
        let mut established = member("proven", Some(1));
        established.fit.review.validated(10, 0);
        established.fit.plan.validated(10, 0);
        assert!(matches!(choose(&[established]), Next::Covered));
    }

    #[test]
    fn other_skills_can_be_measured_while_a_download_is_on_cooldown() {
        let h = History {
            next_scan: now() + 100,
            ..Default::default()
        };
        assert!(matches!(
            choose(&[member("first", Some(2))], &BTreeSet::new(), &h),
            Next::Baseline(Skill::Plan, _)
        ));
    }
}
