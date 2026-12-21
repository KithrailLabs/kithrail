//! Measure the strongest eligible alternatives first. A weak worker alone
//! must not cause a download if another local model already covers the work.
use super::*;
use kithrail_scheduler::experience;
use std::collections::BTreeMap;

pub(super) enum Next {
    Baseline(Skill, WorkerConfig),
    Compare(Skill, u8),
    Explore(Skill, u8),
    Covered,
    Waiting,
}

struct Member {
    worker: WorkerConfig,
    fit: Fit,
    scores: Scores,
    access: BTreeSet<String>,
}

fn choose(members: &[Member], retained: &BTreeSet<Skill>, history: &History) -> Next {
    if members.is_empty() {
        return Next::Waiting;
    }
    let mut needs = Vec::new();
    for skill in probes::ALL {
        if retained.contains(&skill) {
            continue;
        }
        let mut eligible: Vec<_> = members
            .iter()
            .filter(|m| m.access.contains(skill.access()))
            .collect();
        if eligible.is_empty() {
            continue;
        }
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
        eligible.sort_by_key(|m| std::cmp::Reverse(skill.rating(&m.fit).score));
        let action =
            if let Some(untested) = eligible.iter().find(|m| !m.scores.contains_key(&skill)) {
                Next::Baseline(skill, untested.worker.clone())
            } else {
                let best = eligible
                    .iter()
                    .map(|m| m.scores[&skill].correct)
                    .max()
                    .unwrap_or(0);
                if best == 6 {
                    // No strict improvement is possible on these cases.
                    // A future suite or an occasional trial can revisit it.
                    continue;
                }
                Next::Compare(skill, best)
            };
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
        .map_or(Next::Covered, |(_, _, action)| action)
}

impl Runtime {
    pub(super) fn trial_next(
        &self,
        view: &View,
        s: &Settings,
        h: &History,
        policy: &TrialPolicy,
    ) -> Result<Next> {
        let node = self.db.identity().id();
        let usage = self.db.generation_stats(&view.project)?;
        let assignment = s.projects.get(&view.project).context("No project access")?;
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
                return Ok(Next::Waiting);
            };
            let model = worker.model_spec()?;
            let history = experience(view, agent, None);
            let fit = self.fit(
                &view.project,
                &id,
                &history,
                Some(b),
                view.spec.repos.is_empty(),
                usage.iter().filter(|m| m.agent == id),
            )?;
            let scores = self
                .db
                .local(&probes::key(&model.sha256))?
                .unwrap_or_default();
            members.push(Member {
                worker: worker.clone(),
                fit,
                scores,
                access: agent.capabilities.clone(),
            });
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
                if let Some(model) = models.models.iter().find(|m| &m.name == name)
                    && s.check_model(model, Some(&view.spec)).is_ok()
                    && self.model_storage(model)?.is_file()
                    && let Some(scores) = self
                        .db
                        .local::<BTreeMap<Skill, Score>>(&probes::key(&model.sha256))?
                {
                    retained.extend(
                        scores
                            .into_iter()
                            .filter_map(|(k, v)| v.adequate().then_some(k)),
                    );
                }
            }
        }
        let links = self.state.lock().links.clone();
        if !links.is_empty() {
            let charter = self.db.charter(&view.project)?;
            let online = team::online(&links, view, charter.current(), now());
            let scores = view
                .agents
                .iter()
                .filter(|(_, a)| online.contains(&a.node))
                .map(|(id, a)| (id.clone(), Fit::learned(&experience(view, a, None))))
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
        if matches!(ordinary, Next::Baseline(..) | Next::Waiting) {
            return Ok(ordinary);
        }
        if h.next_explore <= now() && (policy.explore || policy.try_reports) {
            let mut excluded = h.seen.clone();
            excluded.extend(
                ollama::LocalModels::read(&self.db)?
                    .models
                    .iter()
                    .map(|m| m.sha256.clone()),
            );
            let active = allowed(view, s);
            let can = |skill: Skill| members.iter().any(|m| m.access.contains(skill.access()));
            let peer = self
                .recommendation(view, policy, &active, &excluded, h.available(policy), can)?
                .map(|r| r.skill);
            // The first real gap takes precedence. Rotate occasional tests
            // across devices even when there are no local failures.
            let rotation =
                if policy.explore && (matches!(ordinary, Next::Covered) || h.next_explore > 0) {
                    let eligible: Vec<_> = probes::ALL.into_iter().filter(|s| can(*s)).collect();
                    let seed = digest(&(&view.project, &node, now() / WEEK));
                    let index = usize::from_str_radix(&seed[..6], 16)?;
                    eligible.get(index % eligible.len().max(1)).copied()
                } else {
                    None
                };
            if let Some(skill) = peer.or(rotation) {
                let mut best = 0;
                for m in members.iter().filter(|m| m.access.contains(skill.access())) {
                    if let Some(score) = m.scores.get(&skill) {
                        best = best.max(score.correct)
                    } else {
                        return Ok(Next::Baseline(skill, m.worker.clone()));
                    }
                }
                return Ok(Next::Explore(skill, best));
            }
        }
        Ok(ordinary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
            fit,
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
