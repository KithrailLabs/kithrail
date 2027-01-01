//! First-run recommendations use the whole project's signed results.
//! No invitation or model recommendation is a local execution grant.
use super::*;
use kithrail_inference::Model;
use kithrail_scheduler::{Experience, Rating};
use std::collections::BTreeMap;

pub(crate) const ROLES: [&str; 5] = ["classify", "plan", "implement", "review", "assist"];

/// An operator without a currently eligible review seat can still plan or
/// classify. Registration and the project policy must both permit each role.
pub(crate) fn available_roles(
    agent: &Agent,
    reviewer: bool,
    identified: bool,
) -> impl Iterator<Item = &'static str> + '_ {
    ROLES.into_iter().filter(move |role| {
        agent.capabilities.contains(*role)
            && match *role {
                "review" => reviewer,
                "implement" | "assist" => identified,
                _ => true,
            }
    })
}

#[derive(Default)]
pub(super) struct Group {
    pub peers: BTreeSet<Id>,
    pub proven: BTreeSet<Skill>,
    pub reviewers: usize,
    represented: BTreeSet<String>,
    copies: BTreeSet<String>,
    roles: BTreeSet<&'static str>,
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
            if view.retired_agents.contains_key(id)
                || !group.peers.contains(&a.node)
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
            group.roles.extend(available_roles(
                a,
                seat.is_some(),
                policy.author_identified(&a.node),
            ));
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

/// The team picker and the dashboard must use the same ranked, screened
/// weights. An independent catalog scan misses private and peer warnings.
#[derive(Serialize)]
pub(crate) struct Selection {
    picks: Vec<Pick>,
    held: Map<&'static str>,
    download_bytes: u64,
    peers: usize,
    reviewers: usize,
    review_gap: Option<ReviewGap>,
    peer_strengths: BTreeSet<Skill>,
    memory_mib: u64,
    /// One model alongside a guest, after the owner's reserve. Neither
    /// this sample nor the installed capacity above authorizes dispatch.
    available_memory_mib: Option<u64>,
    /// Additional free RAM for the largest pick and guest at this reading.
    extra_memory_mib: Option<u64>,
    free_disk_mib: Option<u64>,
    problem: Option<String>,
    #[serde(skip)]
    peer_roles: BTreeSet<&'static str>,
    #[serde(skip)]
    documents: bool,
}

/// Only covers the proposed local models and currently available peers.
/// Other providers may already be able to cover the missing reviewers.
#[derive(Serialize)]
struct ReviewGap {
    missing: usize,
    extra_disk_mib: Option<u64>,
}

impl Selection {
    pub(crate) fn gaps<'m>(
        &self,
        local: &BTreeSet<&'static str>,
        models: &'m [Model],
    ) -> (Vec<&'static str>, Vec<&'m Model>) {
        let missing = ROLES
            .into_iter()
            .filter(|role| !local.contains(*role) && !self.peer_roles.contains(*role))
            .collect::<Vec<_>>();
        let matches = self
            .picks
            .iter()
            .filter_map(|pick| {
                let model = models.iter().find(|m| m.name == pick.model)?;
                model
                    .skills
                    .iter()
                    .any(|skill| {
                        missing.contains(&skill.as_str())
                            || (self.documents
                                && skill == "draft"
                                && missing.contains(&"implement"))
                    })
                    .then_some(model)
            })
            .collect();
        (missing, matches)
    }
}

struct OptionRow<'a> {
    model: &'a Model,
    cached: bool,
    current: bool,
    fit: Fit,
    history: u64,
}

impl OptionRow<'_> {
    fn download_bytes(&self) -> u64 {
        if self.cached { 0 } else { self.model.bytes }
    }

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

// Consider each screened set of weights once, at its cheapest available
// price. An alias still pays its own price if it wins the ranking.
fn distinct_prices<'m>(rows: &[OptionRow<'m>], memory_mib: Option<u64>) -> Vec<(u64, &'m str)> {
    let mut prices: Vec<_> = rows
        .iter()
        .filter(|r| memory_mib.is_none_or(|limit| u64::from(r.model.ram_mib) <= limit))
        .map(|r| (r.download_bytes(), r.model.sha256.as_str()))
        .collect();
    prices.sort_unstable();
    let mut seen = BTreeSet::new();
    prices.retain(|&(_, hash)| seen.insert(hash));
    prices
}

fn affordable(prices: &[(u64, &str)], disk: u64, goal: usize, exclude: Option<&str>) -> usize {
    prices
        .iter()
        .copied()
        .filter(|&(_, hash)| Some(hash) != exclude)
        .take(goal)
        .scan(disk, |left, (cost, _)| {
            *left = left.checked_sub(cost)?;
            Some(())
        })
        .count()
}

/// Return the recommended weights plus the least download needed to reach
/// the target, if that many distinct choices are eligible.
fn pick(
    mut rows: Vec<OptionRow<'_>>,
    mut group: Group,
    skills: &[Skill],
    mut disk: u64,
    goal: usize,
    available_memory_mib: Option<u64>,
) -> (Vec<Pick>, Option<u64>) {
    let mut picked = Vec::new();
    let mut covered = BTreeMap::new();
    let mut prices = distinct_prices(&rows, None);
    let minimum = prices.get(..goal).and_then(|choices| {
        choices
            .iter()
            .try_fold(0u64, |sum, (cost, _)| sum.checked_add(*cost))
    });
    // Prefer models that can run one at a time at this reading, without
    // sacrificing a reviewer to transient load. Keep the installed-capacity
    // disk estimate so releasing RAM cannot change the quoted storage floor.
    if let Some(limit) = available_memory_mib
        && rows.iter().any(|r| u64::from(r.model.ram_mib) > limit)
    {
        let live = distinct_prices(&rows, Some(limit));
        if affordable(&live, disk, goal, None) == affordable(&prices, disk, goal, None) {
            rows.retain(|r| u64::from(r.model.ram_mib) <= limit);
            prices = live;
        }
    }
    while picked.len() < goal {
        // A large first download can strand an otherwise affordable team
        // without an independent reviewer. Rank by achievable team size up
        // to the existing goal, then apply the usual fit and cache scores.
        let remaining = goal - picked.len() - 1;
        let Some((index, _, (_, strength))) = rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let budget = disk.checked_sub(r.download_bytes())?;
                let others = affordable(&prices, budget, remaining, Some(&r.model.sha256));
                Some((i, others, r.value(&group, &covered, skills)))
            })
            .max_by_key(|(_, others, (value, _))| (*others, *value))
        else {
            break;
        };
        let r = rows.remove(index);
        prices.retain(|&(_, hash)| hash != r.model.sha256.as_str());
        rows.retain(|other| other.model.sha256 != r.model.sha256);
        let bytes = r.download_bytes();
        disk -= bytes;
        let diverse = group.represented.insert(r.model.family.clone());
        let reason = if available_memory_mib.is_some_and(|limit| u64::from(r.model.ram_mib) > limit)
        {
            "Needed more free memory at selection"
        } else if r.history >= 3 {
            "Measured on this project"
        } else if r.current {
            "Already connected here"
        } else if diverse && !picked.is_empty() {
            "Adds a different model family"
        } else if r.cached {
            "Weights already on this computer"
        } else {
            "Fits installed memory and disk limits"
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
    (picked, minimum)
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
        if view.retired_agents.contains_key(id)
            || a.provider != "local"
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
    #[cfg(test)]
    pub(crate) fn recommend_team(&self, input: Recommendation<'_>) -> Result<Value> {
        Ok(serde_json::to_value(self.team_selection(input)?)?)
    }

    pub(crate) fn team_selection(&self, input: Recommendation<'_>) -> Result<Selection> {
        self.team_selection_with_space(input, kithrail_isolation::free_mib(&self.home).ok())
    }

    fn team_selection_with_space(
        &self,
        input: Recommendation<'_>,
        free_disk_mib: Option<u64>,
    ) -> Result<Selection> {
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
        let mut group = Group::read(view, policy, links, fit, &me);
        let peer_roles = std::mem::take(&mut group.roles);
        let reviewer = policy.evaluator(&me, now()).is_some();
        let identified = policy.author_identified(&me);
        let peers = group.peers.len();
        let reviewers = group.reviewers;
        let peer_strengths = group.proven.clone();
        let vm = s.limits().guest;
        let reserve = u64::from(s.contribution.min_free_mib) + u64::from(vm.memory_mib);
        let memory = health.total_mib.saturating_sub(reserve);
        let free = (health.total_mib > 0 && health.free_mib <= health.total_mib)
            .then_some(health.free_mib);
        let available = free.map(|mib| mib.saturating_sub(reserve));
        let disk_reserve = u64::from(vm.min_free_mib) + u64::from(vm.disk_mib);
        let disk = free_disk_mib
            .unwrap_or_default()
            .saturating_sub(disk_reserve)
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
            let current_binding = s.bindings.values().find(|b| {
                b.model == model.name
                    && matches!(b.endpoint, Endpoint::Local { .. })
                    && b.projects.contains(&view.project)
            });
            let current = current_binding.is_some();
            let id = current_binding
                .map(|b| crate::workflow::identity(&me, b))
                .unwrap_or_else(|| Agent::identity(&me, "local", &model.name));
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
            if let Some(known) = fit
                .get(&id)
                .filter(|_| !view.retired_agents.contains_key(&id))
            {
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
        let private_review = compatible && reviewer && policy.public_reviews.is_none();
        let goal = if private_review {
            let cached: BTreeSet<_> = rows
                .iter()
                .filter(|r| r.cached)
                .map(|r| &r.model.sha256)
                .collect();
            let extra = usize::from(cached.len() >= 4);
            (3 + extra).saturating_sub(reviewers.min(3)).max(1)
        } else {
            1
        };
        // Only report a storage shortage for weights that pass every
        // non-storage gate. A cached pick needs no download space.
        let smallest = rows
            .iter()
            .filter(|row| !row.cached)
            .map(|row| row.model.bytes.div_ceil(MIB))
            .min();
        // Reserve one author and the two required routine approvals. The
        // optional fourth model can help a split vote, but is never required
        // for the initial recommendation. Only give a storage estimate if a
        // different mix of eligible weights can actually close the gap.
        let needed = 3usize.saturating_sub(reviewers);
        let (picks, minimum) = pick(rows, group, &skills, disk, goal, available);
        let extra_memory_mib = picks
            .iter()
            .map(|p| u64::from(p.ram_mib) + reserve)
            .max()
            .zip(free)
            .and_then(|(need, free)| need.checked_sub(free))
            .filter(|&extra| extra > 0);
        let review_gap =
            (private_review && identified && !picks.is_empty() && picks.len() < needed).then(
                || ReviewGap {
                    missing: needed - picks.len(),
                    extra_disk_mib: minimum
                        .and_then(|bytes| disk_reserve.checked_add(bytes.div_ceil(MIB)))
                        .zip(free_disk_mib)
                        .and_then(|(need, free)| need.checked_sub(free))
                        .filter(|&extra| extra > 0),
                },
            );
        let bytes = picks
            .iter()
            .try_fold(0u64, |sum, p| sum.checked_add(p.bytes))
            .context("Recommended model downloads exceed the storage limit")?;
        let problem = if health.total_mib == 0 {
            Some("Waiting for a memory reading".into())
        } else if !local {
            Some("The project does not allow local models".into())
        } else if picks.is_empty()
            && let Some(download) = smallest
        {
            Some(if free_disk_mib.is_some() {
                format!(
                    "Not enough disk space. The smallest eligible download needs {download} MiB plus {disk_reserve} MiB reserved for the private VM and free space. Allow at least {} MiB free.",
                    download + disk_reserve
                )
            } else {
                "Cannot check free disk space for a model download. Check storage and try again."
                    .into()
            })
        } else if picks.is_empty() && !held.is_empty() {
            Some(
                "No eligible recommendation. Check model comparisons and device limits in Resources.".into(),
            )
        } else if picks.is_empty() {
            Some(
                "No available model fits the license, memory and storage limits. Review limits or import a compatible model.".into(),
            )
        } else {
            None
        };
        Ok(Selection {
            picks,
            held,
            download_bytes: bytes,
            peers,
            reviewers,
            review_gap,
            peer_strengths,
            memory_mib: memory,
            available_memory_mib: available,
            extra_memory_mib,
            free_disk_mib,
            problem,
            peer_roles,
            documents: docs,
        })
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
                    personality: None,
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
        assert!(g.roles.contains("review"));
        let mut archived = v.clone();
        for id in v.agents.keys() {
            archived
                .retired_agents
                .insert(id.clone(), digest("retired"));
        }
        let retired = Group::read(&archived, ch.current(), &links, &scores, &me);
        assert_eq!(retired.reviewers, 0);
        assert!(retired.roles.is_empty());
        assert!(retired.represented.is_empty());
        assert!(retired.proven.is_empty());
        assert!(!archived.agents.is_empty());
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
        let select = |view: &View,
                      policy: &Policy,
                      settings: &Settings,
                      total_mib,
                      cached: bool,
                      disk|
         -> Result<Value> {
            let selection = rt.team_selection_with_space(
                Recommendation {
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
                    installed: if cached { &installed } else { &[] },
                    models: std::slice::from_ref(model),
                    compatible: true,
                },
                disk,
            )?;
            Ok(serde_json::to_value(selection)?)
        };
        let recommend = |view: &View, policy: &Policy, settings: &Settings, total_mib| {
            select(view, policy, settings, total_mib, true, Some(0))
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
        let guest = settings.limits().guest;
        let reserved = u64::from(guest.min_free_mib) + u64::from(guest.disk_mib);
        let download = model.bytes.div_ceil(MIB);
        let required = reserved + download;
        let short = select(&v, &policy, &settings, minimum, false, Some(required - 1))?;
        let problem = short["problem"].as_str().unwrap();
        assert!(problem.contains("Not enough disk space"));
        for amount in [download, reserved, required] {
            assert!(problem.contains(&format!("{amount} MiB")));
        }
        assert_eq!(short["free_disk_mib"], required - 1);
        blocked(short);
        let unknown = select(&v, &policy, &settings, minimum, false, None)?;
        assert!(unknown["free_disk_mib"].is_null());
        assert!(
            unknown["problem"]
                .as_str()
                .unwrap()
                .contains("Cannot check")
        );
        blocked(unknown);
        let exact = select(&v, &policy, &settings, minimum, false, Some(required))?;
        assert!(exact["problem"].is_null());
        assert_eq!(exact["picks"][0]["model"], model.name);
        assert_eq!(exact["download_bytes"], model.bytes);
        let mit = ModelLicenses([ModelLicense::Mit].into());
        v.spec.allowed_model_licenses = Some(mit.clone());
        blocked(recommend(&v, &policy, &settings, minimum)?);
        let restricted = select(&v, &policy, &settings, minimum, false, Some(0))?;
        assert!(restricted["problem"].as_str().unwrap().contains("license"));
        blocked(restricted);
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
    fn first_coding_team_keeps_two_reviewers_when_three_models_fit() -> Result<()> {
        let home = tempfile::tempdir()?;
        let db = Store::open(home.path().join("db"), Identity::generate())?;
        let project = db.create(kithrail_project::example()?.0)?;
        let rt = Runtime::new(db, home.path().into(), None)?;
        let view = rt.db.view(&project)?;
        let charter = rt.db.charter(&project)?;
        let settings = rt.settings();
        let guest = settings.limits().guest;
        let reserved = u64::from(guest.min_free_mib) + u64::from(guest.disk_mib);
        let floor = u64::from(guest.memory_mib) + u64::from(settings.contribution.min_free_mib);
        let total_mib = floor + 6144;
        let mut models = kithrail_inference::catalog()?;
        models.retain(|model| {
            matches!(
                model.name.as_str(),
                "qwen3-0.6b-q8" | "qwen2.5-coder-1.5b-q4" | "qwen3-1.7b-q8" | "qwen3-4b-q4"
            )
        });
        let select_at = |space: u64, installed: &[String], holds: &ModelHolds, free_mib| {
            rt.team_selection_with_space(
                Recommendation {
                    view: &view,
                    policy: charter.current(),
                    holds,
                    settings: &settings,
                    health: &Health {
                        total_mib,
                        free_mib,
                        ..Default::default()
                    },
                    links: &Map::new(),
                    fit: &Map::new(),
                    history: &Map::new(),
                    installed,
                    models: &models,
                    compatible: true,
                },
                Some(reserved + space),
            )
        };
        let select = |space, installed: &[String], holds: &ModelHolds| {
            select_at(space, installed, holds, total_mib)
        };
        let clear = ModelHolds::default();
        let large = "qwen3-4b-q4";
        // The strongest cold-start model takes the first slot only if
        // enough space remains for two distinct independent reviewers.
        let roomy = select(8192, &[], &clear)?;
        assert_eq!(roomy.picks.len(), 3);
        assert!(roomy.review_gap.is_none());
        assert_eq!(roomy.picks[0].model, large);
        assert_eq!(roomy.memory_mib, 6144);
        assert_eq!(roomy.available_memory_mib, Some(6144));
        assert!(roomy.extra_memory_mib.is_none());

        // A model and a guest must fit at the same time to implement.
        // The models take turns, so their memory floors are not additive.
        let live = select_at(8192, &[], &clear, floor + 4096)?;
        assert_eq!(live.picks.len(), 3);
        assert!(live.picks.iter().all(|p| p.ram_mib <= 4096));
        assert_eq!(live.available_memory_mib, Some(4096));
        assert!(live.extra_memory_mib.is_none() && live.review_gap.is_none());
        let waiting = select_at(8192, &[], &clear, floor + 4095)?;
        assert_eq!(waiting.picks.len(), 3);
        assert_eq!(waiting.picks[0].model, large);
        assert!(waiting.problem.is_none());
        let wire = serde_json::to_value(&waiting)?;
        assert_eq!(wire["available_memory_mib"], 4095);
        assert_eq!(wire["extra_memory_mib"], 1537);
        let recovered = select_at(8192, &[], &clear, floor + 5632)?;
        assert_eq!(recovered.picks[0].model, large);
        assert!(recovered.extra_memory_mib.is_none());

        let empty = select_at(8192, &[], &clear, 0)?;
        assert_eq!(empty.available_memory_mib, Some(0));
        assert_eq!(empty.extra_memory_mib, Some(floor + 5632));
        let invalid = select_at(8192, &[], &clear, total_mib + 1)?;
        assert_eq!(invalid.picks[0].model, large);
        assert!(invalid.available_memory_mib.is_none() && invalid.extra_memory_mib.is_none());
        for space in [3500, 3425] {
            let plan = select(space, &[], &clear)?;
            assert_eq!(plan.picks.len(), 3);
            assert!(plan.review_gap.is_none());
            assert!(plan.picks.iter().all(|p| p.model != large));
            assert_eq!(plan.download_bytes.div_ceil(MIB), 3425);
            assert!(plan.download_bytes <= space * MIB);
        }
        let partial = select(3424, &[], &clear)?;
        assert_eq!(partial.picks.len(), 2);
        let gap = partial.review_gap.unwrap();
        assert_eq!((gap.missing, gap.extra_disk_mib), (1, Some(1)));
        assert!(partial.problem.is_none());
        assert_eq!(partial.picks[0].model, large);
        assert!(partial.download_bytes <= 3424 * MIB);
        let smaller = select_at(3424, &[], &clear, floor + 4096)?;
        assert_eq!(smaller.picks.len(), 2);
        assert!(smaller.extra_memory_mib.is_none());
        assert_eq!(smaller.review_gap.unwrap().extra_disk_mib, Some(1));
        let cached = select(1700, &[large.into()], &clear)?;
        assert_eq!(cached.picks.len(), 3);
        assert!(cached.review_gap.is_none());
        assert_eq!(cached.picks[0].model, large);
        assert_eq!(cached.picks[0].bytes, 0);
        // Replacing this cached model would exceed the available disk.
        let limited = select_at(1700, &[large.into()], &clear, floor + 4096)?;
        assert_eq!(limited.picks.len(), 3);
        assert_eq!(limited.picks[0].model, large);
        assert!(limited.download_bytes <= 1700 * MIB);
        assert_eq!(limited.extra_memory_mib, Some(1536));
        assert!(limited.picks[0].reason.contains("more free memory"));
        assert!(
            limited.picks[1..]
                .iter()
                .all(|p| !p.reason.contains("more free memory"))
        );
        let mut held = ModelHolds::default();
        let smallest = models.iter().min_by_key(|m| m.bytes).unwrap();
        held.warnings.insert(smallest.sha256.clone());
        let restricted = select_at(8192, &[], &held, floor + 4096)?;
        assert_eq!(restricted.picks.len(), 3);
        assert!(restricted.picks.iter().all(|p| p.model != smallest.name));
        assert_eq!(restricted.extra_memory_mib, Some(1536));
        let screened = select(3500, &[], &held)?;
        assert_eq!(screened.picks.len(), 2);
        // Extra storage can fit a different set, without using the held model.
        assert!(screened.review_gap.unwrap().extra_disk_mib.unwrap() > 0);
        assert_eq!(screened.picks[0].model, large);
        assert!(screened.picks.iter().all(|p| p.model != smallest.name));
        let next = models.iter().find(|m| m.name == large).unwrap();
        held.warnings.insert(next.sha256.clone());
        let fewer = select(8192, &[], &held)?;
        let gap = fewer.review_gap.unwrap();
        assert_eq!((gap.missing, gap.extra_disk_mib), (1, None));
        Ok(())
    }

    #[test]
    fn temporary_memory_pressure_cannot_turn_a_cached_alias_into_a_reviewer() -> Result<()> {
        let mut models = kithrail_inference::catalog()?;
        models.truncate(3);
        for (model, ram) in models.iter_mut().zip([2048, 3072, 4096]) {
            model.ram_mib = ram;
        }
        let mut alias = models[0].clone();
        alias.name = "retagged".into();
        models.push(alias);
        let rows = models
            .iter()
            .map(|model| OptionRow {
                model,
                cached: true,
                current: false,
                fit: Fit::default(),
                history: 0,
            })
            .collect();
        // Three names fit now but only two independent sets of weights.
        // Keep the third, larger model and report its current limitation.
        let (picks, minimum) = pick(rows, Group::default(), &[Skill::Review], 0, 3, Some(3072));
        assert_eq!(minimum, Some(0));
        assert_eq!(picks.len(), 3);
        assert_eq!(picks.iter().filter(|p| p.ram_mib == 2048).count(), 1);
        assert!(
            picks
                .iter()
                .any(|p| p.ram_mib == 4096 && p.reason.contains("more free memory"))
        );
        Ok(())
    }

    #[test]
    fn aliases_cannot_fill_review_seats_or_wrap_the_download_budget() -> Result<()> {
        let mut models = kithrail_inference::catalog()?;
        models.truncate(4);
        for (model, bytes) in models.iter_mut().zip([1, 2, 3, u64::MAX - 2]) {
            model.bytes = bytes;
        }
        let mut alias = models[0].clone();
        alias.name = "same-weights".into();
        models.push(alias);
        let choose = |budget| {
            let rows = models
                .iter()
                .map(|model| {
                    let mut fit = Fit::default();
                    if model.bytes > 3 {
                        fit.implement.validated(12, 0);
                    }
                    OptionRow {
                        model,
                        cached: false,
                        current: false,
                        fit,
                        history: 0,
                    }
                })
                .collect();
            pick(rows, Group::default(), &[Skill::Implement], budget, 3, None)
        };
        let (partial, minimum) = choose(5);
        assert_eq!(partial.len(), 2);
        assert_eq!(minimum, Some(6));
        for budget in [6, u64::MAX] {
            let (picks, minimum) = choose(budget);
            assert_eq!(minimum, Some(6));
            let mut costs: Vec<_> = picks.iter().map(|p| p.bytes).collect();
            costs.sort_unstable();
            assert_eq!(costs, [1, 2, 3]);
        }
        Ok(())
    }

    #[test]
    fn teams_prefer_complementary_skills_without_overspending_disk() -> Result<()> {
        let models = kithrail_inference::catalog()?;
        let mut a = models[0].clone();
        a.bytes = 200 * MIB;
        let mut b = a.clone();
        b.name = "second".into();
        b.sha256 = digest(&b.name);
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
        let (selected, minimum) = pick(rows(), group, &skills, a.bytes, 2, None);
        assert_eq!(minimum, Some(a.bytes + b.bytes));
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].model, a.name);
        assert!(
            pick(rows(), Group::default(), &skills, 0, 2, None)
                .0
                .is_empty()
        );
        let (cached, minimum) = pick(
            vec![
                row(&a, Skill::Implement, false),
                row(&b, Skill::Review, true),
            ],
            Group::default(),
            &skills,
            0,
            2,
            None,
        );
        assert_eq!(minimum, Some(a.bytes));
        assert_eq!(cached[0].model, b.name);
        assert_eq!(cached[0].bytes, 0);
        Ok(())
    }
}
