//! First-run recommendations use the whole project's signed results.
//! No invitation or model recommendation is a local execution grant.
use super::*;
use kithrail_inference::Model;
use kithrail_scheduler::{Experience, Rating};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Group {
    pub peers: BTreeSet<Id>,
    pub proven: BTreeSet<Skill>,
    pub reviewers: usize,
    represented: BTreeSet<String>,
    copies: BTreeSet<String>,
}

/// Availability is a hint. Dispatch still checks grants, reservations,
/// reviewer independence, funding and application-specific requirements.
pub(super) fn online(links: &Map<Link>, view: &View, p: &Policy, now: u64) -> BTreeSet<Id> {
    p.grants
        .values()
        .filter(|g| {
            g.can_execute()
                && g.active(now)
                && g.trusted
                && links.values().any(|link| {
                    link.project == view.project
                        && link.online
                        && link.endpoint == g.device.endpoint
                        && link.last_sync > 0
                        && link.last_sync <= now
                        && link.deferred == 0
                        && link.error.is_none()
                        && now.saturating_sub(link.last_sync) < 180
                })
        })
        .map(|g| g.device.id.clone())
        .collect()
}

impl Group {
    pub(super) fn read(
        view: &View,
        policy: &Policy,
        links: &Map<Link>,
        scores: &Map<Fit>,
        me: &str,
    ) -> Self {
        let at = now();
        let mut operators = BTreeSet::new();
        let mut group = Self {
            peers: online(links, view, policy, at),
            ..Self::default()
        };
        for (id, a) in &view.agents {
            if !group.peers.contains(&a.node)
                || !view.spec.allowed_providers.contains(&a.provider)
                || view.spec.check_agent_license(a).is_err()
                || !prompts::full_name(&a.profile.name)
                || a.capabilities.is_empty()
            {
                continue;
            }
            group.represented.insert(a.family.clone());
            if a.provider == "local" {
                group.copies.insert(a.model.clone());
            }
            // One remote operator can have many agents and devices. Never
            // suggest that its own machines can independently review work
            // produced here. Preserve agent-level seats on ordinary teams.
            let seat = policy.evaluator(&a.node, at).filter(|group| {
                policy
                    .public_reviews
                    .as_ref()
                    .is_none_or(|r| r.operators.get(me).map(String::as_str) != Some(*group))
            });
            if a.capabilities.contains("review")
                && let Some(group_id) = seat
                && (policy.public_reviews.is_none() || operators.insert(group_id))
            {
                group.reviewers += 1;
            }
            let Some(score) = scores.get(id) else {
                continue;
            };
            for skill in probes::ALL {
                if (skill == Skill::Review && seat.is_none())
                    || (matches!(skill, Skill::Implement | Skill::Geometry | Skill::Assist)
                        && !policy.author_identified(&a.node))
                {
                    continue;
                }
                let r = skill.rating(score);
                if a.capabilities.contains(skill.access()) && r.observations >= 3 && r.score >= 5500
                {
                    group.proven.insert(skill);
                }
            }
        }
        group
    }
}

#[derive(Serialize)]
struct Pick {
    model: Id,
    strength: Skill,
    cached: bool,
    bytes: u64,
    ram_mib: u32,
    history: u64,
    reason: &'static str,
}

struct OptionRow<'a> {
    model: &'a Model,
    cached: bool,
    current: bool,
    fit: Fit,
    history: u64,
}

impl OptionRow<'_> {
    fn value(
        &self,
        group: &Group,
        covered: &BTreeMap<Skill, u32>,
        skills: &[Skill],
    ) -> (i64, Skill) {
        let rating = |skill: Skill| {
            let Rating { score, .. } = skill.rating(&self.fit);
            let current = *covered.get(&skill).unwrap_or(&0);
            let w = if group.proven.contains(&skill) { 1 } else { 3 };
            (score.saturating_sub(current) * w + score, skill)
        };
        let mut best = (0, Skill::Plan);
        let mut total = 0i64;
        for &skill in skills {
            let (merit, _) = rating(skill);
            total += i64::from(merit);
            if merit > best.0 {
                best = (merit, skill);
            }
        }
        if !group.represented.contains(&self.model.family) {
            total += 1800;
        }
        if group.copies.contains(&self.model.name) {
            total -= 900;
        }
        if self.current {
            total += 3200;
        }
        if self.cached {
            total += 2500;
        } else {
            total -= self.model.bytes.div_ceil(2 * MIB).min(2500) as i64;
        }
        total -= i64::from(self.model.ram_mib / 4);
        (total, best.1)
    }
}

fn pick(
    mut rows: Vec<OptionRow<'_>>,
    mut group: Group,
    skills: &[Skill],
    mut disk: u64,
    goal: usize,
) -> Vec<Pick> {
    let mut picked = Vec::new();
    let mut covered = BTreeMap::new();
    while picked.len() < goal {
        let Some((index, (_, strength))) = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.cached || r.model.bytes <= disk)
            .map(|(i, r)| (i, r.value(&group, &covered, skills)))
            .max_by_key(|(_, (value, _))| *value)
        else {
            break;
        };
        let r = rows.remove(index);
        let bytes = if r.cached { 0 } else { r.model.bytes };
        disk -= bytes;
        let diverse = group.represented.insert(r.model.family.clone());
        let reason = if r.history >= 3 {
            "Measured on this project"
        } else if r.current {
            "Already connected here"
        } else if diverse && !picked.is_empty() {
            "Adds a different model family"
        } else if r.cached {
            "Ready on this computer"
        } else {
            "Fits the remaining memory and disk limits"
        };
        picked.push(Pick {
            model: r.model.name.clone(),
            strength,
            cached: r.cached,
            bytes,
            ram_mib: r.model.ram_mib,
            history: r.history,
            reason,
        });
        for &skill in skills {
            let old = covered.entry(skill).or_default();
            *old = (*old).max(skill.rating(&r.fit).score);
        }
    }
    picked
}

pub(crate) struct Recommendation<'a> {
    pub view: &'a View,
    pub policy: &'a Policy,
    pub holds: &'a ModelHolds,
    pub settings: &'a Settings,
    pub health: &'a Health,
    pub links: &'a Map<Link>,
    pub fit: &'a Map<Fit>,
    pub history: &'a Map<Experience>,
    pub installed: &'a [String],
    pub models: &'a [Model],
    pub compatible: bool,
}

/// Count each peer's own observations once. Using an arbitrary peer's
/// personal and version totals can inherit outcomes from a revoked peer or
/// give a single device personal weight on a computer that has no history.
fn trusted_history(
    view: &View,
    policy: &Policy,
    history: &Map<Experience>,
    model: &Model,
    me: &str,
) -> Experience {
    let mut result = Experience::default();
    for (id, a) in &view.agents {
        if a.provider != "local"
            || a.model != model.name
            || a.family != model.family
            || !policy
                .execution_grant(&a.node, now())
                .is_ok_and(|g| g.trusted || a.node == me)
            || view.spec.check_agent_license(a).is_err()
        {
            continue;
        }
        let Some(person) = history.get(id) else {
            continue;
        };
        if a.node == me {
            result.personal = person.personal.clone();
            result.geometry = person.geometry.clone();
        } else {
            let stats = &person.personal;
            let pool = &mut result.version;
            pool.attempts = pool.attempts.saturating_add(stats.attempts);
            pool.accepted = pool.accepted.saturating_add(stats.accepted);
            pool.first_pass = pool.first_pass.saturating_add(stats.first_pass);
            pool.reviews = pool.reviews.saturating_add(stats.reviews);
            pool.accurate = pool.accurate.saturating_add(stats.accurate);
        }
    }
    result
}

impl Runtime {
    pub(crate) fn recommend_team(&self, input: Recommendation<'_>) -> Result<Value> {
        let Recommendation {
            view,
            policy,
            holds,
            settings: s,
            health,
            links,
            fit,
            history,
            installed,
            models,
            compatible,
        } = input;
        let me = self.db.identity().id();
        let group = Group::read(view, policy, links, fit, &me);
        let reviewer = policy.evaluator(&me, now()).is_some();
        let identified = policy.author_identified(&me);
        let peers = group.peers.len();
        let reviewers = group.reviewers;
        let peer_strengths = group.proven.clone();
        let vm = s.limits().guest;
        let memory = health
            .total_mib
            .saturating_sub(u64::from(s.contribution.min_free_mib) + u64::from(vm.memory_mib));
        let disk = kithrail_isolation::free_mib(&self.home)
            .unwrap_or_default()
            .saturating_sub(u64::from(vm.min_free_mib) + u64::from(vm.disk_mib))
            .saturating_mul(MIB);
        let mut skills = vec![Skill::Plan, Skill::Classify];
        if identified {
            skills.insert(1, Skill::Assist);
        }
        if compatible {
            if identified {
                skills.insert(0, Skill::Implement);
            }
            if reviewer {
                skills.push(Skill::Review);
            }
        }
        let local = view.spec.allowed_providers.contains("local");
        let mut rows = vec![];
        let mut held = Map::new();
        let docs = view.spec.repos.is_empty();
        for model in models {
            if let Some(reason) = holds.reason(&model.sha256) {
                held.insert(model.name.clone(), reason);
                continue;
            }
            let cached = installed.contains(&model.name);
            if !local
                || u64::from(model.ram_mib) > memory
                || s.check_model(model, Some(&view.spec)).is_err()
                || (!cached && !model.source.starts_with("https://"))
                || s.bindings.values().any(|b| {
                    b.disabled
                        && b.model == model.name
                        && matches!(b.endpoint, Endpoint::Local { .. })
                })
            {
                continue;
            }
            let current = s.bindings.values().any(|b| {
                b.model == model.name
                    && matches!(b.endpoint, Endpoint::Local { .. })
                    && b.projects.contains(&view.project)
            });
            let id = Agent::identity(&me, "local", &model.name);
            let prior = trusted_history(view, policy, history, model, &me);
            let evidence = prior
                .personal
                .attempts
                .saturating_add(prior.personal.reviews)
                .saturating_add(prior.version.attempts)
                .saturating_add(prior.version.reviews);
            let mut rating = Fit::learned(&prior);
            routing::seed(&mut rating, model, docs);
            self.apply_trial_scores(&model.sha256, &mut rating)?;
            if let Some(known) = fit.get(&id) {
                rating = *known;
            }
            rows.push(OptionRow {
                model,
                cached,
                current,
                fit: rating,
                history: evidence,
            });
        }
        // Retain a local fallback even if enough peers are online right now.
        // A fourth cached worker can break a split routine review without
        // requiring another download.
        // On an operator roster, recommending more local downloads cannot
        // cover the two missing independent review seats.
        let goal = if compatible && reviewer && policy.public_reviews.is_none() {
            let extra = usize::from(rows.iter().filter(|r| r.cached).count() >= 4);
            (3 + extra).saturating_sub(reviewers.min(3)).max(1)
        } else {
            1
        };
        let picks = pick(rows, group, &skills, disk, goal);
        let bytes = picks.iter().map(|p| p.bytes).sum::<u64>();
        let problem = if health.total_mib == 0 {
            Some("Waiting for a memory reading")
        } else if !local {
            Some("The project does not allow local models")
        } else if picks.is_empty() && !held.is_empty() {
            Some(
                "No eligible recommendation. Check model comparisons and device limits in Resources.",
            )
        } else if picks.is_empty() {
            Some(
                "No available model fits the license, memory and storage limits. Review limits or import a compatible model.",
            )
        } else {
            None
        };
        Ok(
            json!({"picks":picks,"held":held,"download_bytes":bytes,"peers":peers,"reviewers":reviewers,
            "peer_strengths":peer_strengths,"memory_mib":memory,"problem":problem}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[test]
    fn a_disconnected_peer_keeps_its_history_but_no_longer_covers_the_queue() -> Result<()> {
        let (_dir, rt, p) = super::super::tests::trial_node()?;
        let me = rt.db.identity().id();
        let mut links = Map::new();
        let mut agents = Map::new();
        let mut history = Map::new();
        let mut scores = Map::new();
        let mut binding = crate::tests::local(&p, &["review", "implement", "plan"]);
        let Endpoint::Local { worker } = &binding.endpoint else {
            unreachable!()
        };
        let model = worker.model_spec()?;
        binding.family = model.family.clone();
        for (trusted, attempts) in [(true, 5), (true, 3), (false, 30)] {
            let peer = Identity::generate();
            let device = peer.device();
            links.insert(
                device.id.clone(),
                Link {
                    endpoint: device.endpoint.clone(),
                    project: p.clone(),
                    last_sync: now(),
                    online: true,
                    ..Default::default()
                },
            );
            rt.db.invite(
                &p,
                kithrail_core::Grant {
                    device,
                    trusted,
                    role: Role::Executor,
                    expires: 0,
                },
                600,
            )?;
            let agent = prompts::agent(
                &binding,
                &peer.id(),
                Profile {
                    name: "Sample Worker".into(),
                    presentation: "neutral".into(),
                    avatar: Avatar::default(),
                },
            )?;
            let mut e = Experience::default();
            e.personal.attempts = attempts;
            e.personal.accepted = attempts;
            e.personal.first_pass = attempts;
            // A pooled prior must not be counted again as personal evidence.
            e.version.attempts = 100;
            e.version.accepted = 100;
            e.version.first_pass = 100;
            scores.insert(agent.id(), Fit::learned(&e));
            history.insert(agent.id(), e);
            agents.insert(agent.id(), agent);
        }
        let mut v = rt.db.view(&p)?;
        v.agents = agents;
        let ch = rt.db.charter(&p)?;
        let g = Group::read(&v, ch.current(), &links, &scores, &me);
        assert_eq!(g.reviewers, 2);
        assert!(g.proven.contains(&Skill::Implement));
        assert!(!g.proven.contains(&Skill::Review));
        let mut assigned = ch.current().clone();
        let group = digest(&"remote");
        let mut roster = ReviewRoster {
            operators: g
                .peers
                .iter()
                .map(|id| (id.clone(), group.clone()))
                .collect(),
            excluded: BTreeSet::new(),
        };
        let mut count = |r: &ReviewRoster| {
            assigned.public_reviews = Some(r.clone());
            Group::read(&v, &assigned, &links, &scores, &me).reviewers
        };
        assert_eq!(count(&roster), 1);
        roster.operators.insert(me.clone(), group.clone());
        assert_eq!(count(&roster), 0);
        roster.operators.insert(me.clone(), digest(&"local"));
        roster.excluded.insert(group);
        assert_eq!(count(&roster), 0);
        roster.operators.clear();
        roster.excluded.clear();
        assert_eq!(count(&roster), 0);
        let revoked = g.peers.first().unwrap().clone();
        let link = links.get_mut(&revoked).unwrap();
        link.deferred = 1;
        assert_eq!(
            Group::read(&v, ch.current(), &links, &scores, &me).reviewers,
            1
        );
        for link in links.values_mut() {
            link.last_sync = now() - 300;
        }
        assert_eq!(
            Group::read(&v, ch.current(), &links, &scores, &me).reviewers,
            0
        );
        let e = trusted_history(&v, ch.current(), &history, &model, &me);
        assert_eq!(e.personal.attempts, 0);
        assert_eq!(e.version.attempts, 8);
        rt.db.revoke(&p, &revoked)?;
        let e = trusted_history(&v, rt.db.charter(&p)?.current(), &history, &model, &me);
        assert!(matches!(e.version.attempts, 3 | 5));
        Ok(())
    }

    #[test]
    fn recommendations_keep_cached_weights_within_device_and_project_limits() -> Result<()> {
        let (_dir, rt, p) = super::super::tests::trial_node()?;
        let mut v = rt.db.view(&p)?;
        let mut policy = rt.db.charter(&p)?.current().clone();
        let mut settings = rt.settings();
        let catalog = kithrail_inference::catalog()?;
        let model = catalog.iter().find(|m| m.name == "qwen3-0.6b-q8").unwrap();
        let reserve = u64::from(settings.contribution.min_free_mib)
            + u64::from(settings.limits().guest.memory_mib);
        let minimum = reserve + u64::from(model.ram_mib);
        let installed = vec![model.name.clone()];
        let recommend = |view: &View, policy: &Policy, settings: &Settings, total_mib| {
            rt.recommend_team(Recommendation {
                view,
                policy,
                holds: &ModelHolds::default(),
                settings,
                health: &Health {
                    total_mib,
                    ..Default::default()
                },
                links: &Map::new(),
                fit: &Map::new(),
                history: &Map::new(),
                installed: &installed,
                models: std::slice::from_ref(model),
                compatible: true,
            })
        };
        let blocked = |plan: Value| {
            assert!(plan["problem"].is_string());
            assert_eq!(plan["picks"], json!([]));
            assert_eq!(plan["download_bytes"], 0);
        };
        blocked(recommend(&v, &policy, &settings, minimum - 1)?);
        let plan = recommend(&v, &policy, &settings, minimum)?;
        assert!(plan["problem"].is_null());
        assert_eq!(plan["picks"][0]["model"], model.name);
        assert_eq!(plan["download_bytes"], 0);
        let mit = ModelLicenses([ModelLicense::Mit].into());
        v.spec.allowed_model_licenses = Some(mit.clone());
        blocked(recommend(&v, &policy, &settings, minimum)?);
        v.spec.allowed_model_licenses = None;
        settings.allowed_model_licenses = mit;
        blocked(recommend(&v, &policy, &settings, minimum)?);
        settings.allowed_model_licenses = ModelLicenses::default();
        settings.bindings.get_mut("local").unwrap().disabled = true;
        blocked(recommend(&v, &policy, &settings, minimum)?);
        settings.bindings.get_mut("local").unwrap().disabled = false;
        policy.public_reviews = Some(ReviewRoster {
            operators: Map::new(),
            excluded: BTreeSet::new(),
        });
        let plan = recommend(&v, &policy, &settings, minimum)?;
        assert!(matches!(
            plan["picks"][0]["strength"].as_str(),
            Some("plan" | "classify")
        ));
        v.spec.allowed_providers.remove("local");
        blocked(recommend(&v, &policy, &settings, minimum)?);
        Ok(())
    }

    #[test]
    fn teams_prefer_complementary_skills_without_overspending_disk() -> Result<()> {
        let models = kithrail_inference::catalog()?;
        let mut a = models[0].clone();
        a.bytes = 200 * MIB;
        let mut b = a.clone();
        b.name = "second".into();
        let row = |model, skill, cached| {
            let mut fit = Fit::default();
            match skill {
                Skill::Implement => fit.implement.validated(12, 0),
                Skill::Review => fit.review.validated(12, 0),
                _ => unreachable!(),
            }
            OptionRow {
                model,
                cached,
                current: false,
                fit,
                history: 12,
            }
        };
        let rows = || {
            vec![
                row(&a, Skill::Implement, false),
                row(&b, Skill::Review, false),
            ]
        };
        let skills = [Skill::Implement, Skill::Review];
        let group = Group {
            proven: [Skill::Review].into(),
            ..Default::default()
        };
        let selected = pick(rows(), group, &skills, a.bytes, 2);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].model, a.name);
        assert!(pick(rows(), Group::default(), &skills, 0, 2).is_empty());
        let cached = pick(
            vec![
                row(&a, Skill::Implement, false),
                row(&b, Skill::Review, true),
            ],
            Group::default(),
            &skills,
            0,
            2,
        );
        assert_eq!(cached[0].model, b.name);
        assert_eq!(cached[0].bytes, 0);
        Ok(())
    }
}
