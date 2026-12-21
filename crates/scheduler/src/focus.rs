//! Fair distribution of *eligible* job starts. Project policy and the work
//! mix are separate, so a fixed project split still gets a choice of queues.
use super::priority::TIER;
use anyhow::{Result, ensure};
use kithrail_core::{Id, Map, Priority, digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mode {
    #[default]
    Dynamic,
    Weighted {
        shares: Map<u16>,
    },
    Full {
        project: Id,
    },
}

impl Mode {
    pub fn includes(&self, id: &str) -> bool {
        match self {
            Self::Dynamic => true,
            Self::Weighted { shares } => shares.get(id).is_some_and(|&n| n > 0),
            Self::Full { project } => project == id,
        }
    }

    pub fn validate(&self, known: impl Fn(&str) -> bool) -> Result<()> {
        match self {
            Self::Dynamic => (),
            Self::Full { project } => ensure!(known(project), "Choose an accessible project"),
            Self::Weighted { shares } => {
                ensure!(
                    shares.keys().all(|id| known(id)),
                    "Review the list of accessible projects"
                );
                ensure!(
                    shares.values().all(|&w| w <= 100) && shares.values().any(|&w| w > 0),
                    "Use project weights from 0 to 100 with at least one positive weight"
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum First {
    #[default]
    Critical,
    Directed,
    Mixed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mix {
    pub first: First,
    pub critical: u16,
    pub directed: u16,
    pub dependency: u16,
    pub improvement: u16,
    pub evolution: u16,
}

pub const KINDS: [Priority; 5] = [
    Priority::Critical,
    Priority::Directed,
    Priority::Dependency,
    Priority::Improvement,
    Priority::Evolution,
];

impl Default for Mix {
    fn default() -> Self {
        Self {
            first: First::Critical,
            critical: 100,
            directed: 16,
            dependency: 8,
            improvement: 3,
            evolution: 1,
        }
    }
}

impl Mix {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            KINDS
                .into_iter()
                .all(|kind| (1..=100).contains(&self.weight(kind))),
            "Use whole work weights from 1 to 100"
        );
        Ok(())
    }

    fn weight(&self, kind: Priority) -> u16 {
        match kind {
            Priority::Critical => self.critical,
            Priority::Directed => self.directed,
            Priority::Dependency => self.dependency,
            Priority::Improvement => self.improvement,
            Priority::Evolution => self.evolution,
        }
    }

    fn tier(&self, kind: Priority) -> u8 {
        match (self.first, kind) {
            (First::Mixed, _) => 0,
            (_, Priority::Critical) => 2,
            (First::Directed, Priority::Directed) => 1,
            _ => 0,
        }
    }

    fn points(&self, kind: Priority, age: u64) -> u64 {
        // Every twelve hours a waiting item earns at least the next higher
        // weight. Age cannot turn ordinary work into an emergency, reduce a
        // user-chosen weight, or change the original kind of work.
        let index = KINDS.iter().position(|&k| k == kind).unwrap();
        let steps = (age / TIER).min(4) as usize;
        let first = index.saturating_sub(steps).max(1.min(index));
        KINDS[first..=index]
            .iter()
            .map(|&k| u64::from(self.weight(k)))
            .max()
            .unwrap()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub projects: Mode,
    pub mix: Mix,
}

impl Policy {
    pub fn revision(&self) -> Id {
        digest(&("project-focus/v1", self))
    }
}

#[derive(Clone, Default, Debug, Serialize)]
pub struct Queue {
    pub waiting: usize,
    pub active: usize,
    #[serde(skip)]
    points: u64,
    /// Conditional share within this project.
    pub share: f64,
}

#[derive(Clone, Default, Debug, Serialize)]
pub struct Demand {
    pub active: usize,
    pub queues: BTreeMap<Priority, Queue>,
    pub share: f64,
}

impl Demand {
    /// Each distinct objective awaiting a plan or task awaiting a step is
    /// counted once, even if many agents can do it.
    pub fn add(&mut self, mix: &Mix, kind: Priority, age: u64) {
        let q = self.queues.entry(kind).or_default();
        q.waiting += 1;
        q.points = q.points.saturating_add(mix.points(kind, age));
    }

    pub fn cover(&mut self, kind: Priority) {
        self.active += 1;
        self.queues.entry(kind).or_default().active += 1;
    }
}

// Credits are in fractions of one start. Never store machine-dependent
// floating point state. Each contest pays out only what it just distributed.
const SCALE: i64 = 1_000_000_000;
type Credits<K> = BTreeMap<K, i64>;

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    projects: Credits<Id>,
    queues: Map<Credits<Priority>>,
}

#[derive(Debug)]
pub struct Turn {
    pub project: Id,
    pub kind: Priority,
    pub history: History,
}

fn pressure(points: u64, active: usize) -> u128 {
    (u128::from(points) * SCALE as u128 / (active as u128 + 1)).max(1)
}

fn fractions<K: Ord + Clone>(scores: BTreeMap<K, u128>) -> Credits<K> {
    let sum = scores.values().sum::<u128>();
    scores
        .into_iter()
        .map(|(k, score)| (k, (score * SCALE as u128 / sum).max(1) as i64))
        .collect()
}

fn choose<K: Ord + Clone + Serialize>(
    node: &str,
    weights: &Credits<K>,
    credits: &mut Credits<K>,
) -> K {
    if weights.len() == 1 {
        return weights.first_key_value().unwrap().0.clone();
    }
    // A queue can spend its existing credit when it returns. Paused, empty
    // and ineligible queues never receive new credit.
    for (k, w) in weights {
        *credits.entry(k.clone()).or_default() += w;
    }
    let selected = weights
        .keys()
        .max_by(|a, b| {
            credits[*a].cmp(&credits[*b]).then_with(|| {
                // Different machines need not break a tie the same way.
                digest(&(node, a)).cmp(&digest(&(node, b)))
            })
        })
        .unwrap()
        .clone();
    *credits.get_mut(&selected).unwrap() -= weights.values().sum::<i64>();
    credits.retain(|_, v| *v != 0);
    selected
}

impl Policy {
    /// Compute both the visible distribution and the next turn. Persist
    /// returned history only after a resource reservation actually succeeds.
    pub fn allocate(&self, node: &str, history: &History, work: &mut Map<Demand>) -> Option<Turn> {
        let mut top = None;
        for (id, p) in work.iter_mut() {
            p.share = 0.0;
            for (&kind, q) in &mut p.queues {
                q.share = 0.0;
                if self.projects.includes(id) && q.waiting > 0 {
                    top = top.max(Some(self.mix.tier(kind)));
                }
            }
        }
        let first = top?;
        let mut projects = Map::new();
        let mut queues = Map::new();
        for (id, p) in work.iter_mut().filter(|(id, _)| self.projects.includes(id)) {
            let mut kinds = BTreeMap::new();
            let mut points = 0u64;
            for (&kind, q) in &p.queues {
                if q.waiting != 0 && self.mix.tier(kind) == first {
                    points = points.saturating_add(q.points);
                    kinds.insert(kind, pressure(q.points, q.active));
                }
            }
            if kinds.is_empty() {
                continue;
            }
            // Avoid charging twice for coverage. First divide project demand
            // by all its agents, then divide its share between its queues
            // according to the agents already working on each kind.
            let score = match &self.projects {
                Mode::Dynamic => pressure(points, p.active),
                Mode::Weighted { shares } => u128::from(shares[id]),
                Mode::Full { .. } => 1,
            };
            projects.insert(id.clone(), score);
            let weights = fractions(kinds);
            for (kind, w) in &weights {
                p.queues.get_mut(kind).unwrap().share = *w as f64 / SCALE as f64;
            }
            queues.insert(id.clone(), weights);
        }
        let weights = fractions(projects);
        for (id, w) in &weights {
            work.get_mut(id).unwrap().share = *w as f64 / SCALE as f64;
        }
        let mut history = history.clone();
        let project = choose(node, &weights, &mut history.projects);
        let kind = choose(
            node,
            &queues[&project],
            history.queues.entry(project.clone()).or_default(),
        );
        history.queues.retain(|_, v| !v.is_empty());
        Some(Turn {
            project,
            kind,
            history,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Priority::*;

    fn items(mix: &Mix, k: Priority, waiting: usize, active: usize) -> Demand {
        let mut demand = Demand::default();
        for _ in 0..waiting {
            demand.add(mix, k, 0);
        }
        for _ in 0..active {
            demand.cover(k);
        }
        demand
    }

    fn example(policy: &Policy) -> Map<Demand> {
        Map::from([
            ("covered".into(), items(&policy.mix, Directed, 20, 3)),
            ("unattended".into(), items(&policy.mix, Directed, 10, 0)),
        ])
    }

    fn counts(
        policy: &Policy,
        mut work: Map<Demand>,
        n: usize,
    ) -> (Map<usize>, BTreeMap<Priority, usize>) {
        let mut projects = Map::new();
        let mut queues = BTreeMap::new();
        let mut history = History::default();
        for _ in 0..n {
            let t = policy.allocate("computer", &history, &mut work).unwrap();
            *projects.entry(t.project).or_default() += 1;
            *queues.entry(t.kind).or_default() += 1;
            history = serde_json::from_value(serde_json::to_value(&t.history).unwrap()).unwrap();
        }
        (projects, queues)
    }

    #[test]
    fn dynamic_shares_reflect_backlog_and_coverage() {
        let p = Policy::default();
        let mut work = example(&p);
        let t = p
            .allocate("computer", &History::default(), &mut work)
            .unwrap();
        assert_eq!(t.project, "unattended");
        assert!((work["unattended"].share - 2.0 / 3.0).abs() < 1e-8);
        let (totals, _) = counts(&p, work, 300);
        assert_eq!(totals["covered"], 100);
        assert_eq!(totals["unattended"], 200);
    }

    #[test]
    fn a_queue_with_the_same_weight_and_fewer_agents_gets_more_starts() {
        let mut p = Policy::default();
        p.mix.dependency = p.mix.directed;
        let mut one = items(&p.mix, Directed, 20, 3);
        for _ in 0..10 {
            one.add(&p.mix, Dependency, 0);
        }
        let work = Map::from([("project".into(), one)]);
        let (_, totals) = counts(&p, work, 120);
        assert_eq!(totals[&Dependency], 80);
        assert_eq!(totals[&Directed], 40);
    }

    #[test]
    fn fixed_project_weights_and_work_weights_are_independent() {
        let mut p = Policy::default();
        p.mix.directed = 3;
        p.mix.improvement = 1;
        p.projects = Mode::Weighted {
            shares: Map::from([
                ("covered".into(), 75),
                ("unattended".into(), 25),
                ("off".into(), 0),
            ]),
        };
        let mut work = example(&p);
        // Equal volumes inside each project. Coverage differs across projects.
        for (id, item) in &mut work {
            for _ in 0..if id == "covered" { 20 } else { 10 } {
                item.add(&p.mix, Improvement, 0);
            }
            if id == "covered" {
                for _ in 0..3 {
                    item.cover(Improvement);
                }
            }
        }
        work.insert("off".into(), items(&p.mix, Critical, 125, 0));
        work.insert("new".into(), items(&p.mix, Critical, 1, 0));
        let (projects, queues) = counts(&p, work, 160);
        assert_eq!(
            projects,
            Map::from([("covered".into(), 120), ("unattended".into(), 40)])
        );
        assert_eq!(queues, BTreeMap::from([(Directed, 120), (Improvement, 40)]));
    }

    #[test]
    fn strict_first_uses_every_available_slot_and_mixed_honors_all_five_weights() {
        let mut p = Policy::default();
        p.mix.critical = 1;
        p.mix.directed = 2;
        p.mix.dependency = 3;
        p.mix.improvement = 4;
        p.mix.evolution = 5;
        let mut d = Demand::default();
        for k in KINDS {
            d.add(&p.mix, k, 0);
        }
        let work = Map::from([("project".into(), d)]);
        assert_eq!(
            counts(&p, work.clone(), 20).1,
            BTreeMap::from([(Critical, 20)])
        );
        p.mix.first = First::Directed;
        let mut low = work.clone();
        low.get_mut("project").unwrap().queues.remove(&Critical);
        assert_eq!(counts(&p, low, 12).1, BTreeMap::from([(Directed, 12)]));
        p.mix.first = First::Mixed;
        assert_eq!(
            counts(&p, work, 150).1,
            BTreeMap::from([
                (Critical, 10),
                (Directed, 20),
                (Dependency, 30),
                (Improvement, 40),
                (Evolution, 50)
            ])
        );
    }

    #[test]
    fn excluded_or_empty_projects_receive_no_capacity_even_with_incidents() {
        let mut p = Policy::default();
        let mut work = example(&p);
        work.get_mut("covered").unwrap().add(&p.mix, Critical, 0);
        let history = History::default();
        assert_eq!(
            p.allocate("node", &history, &mut work).unwrap().project,
            "covered"
        );
        p.projects = Mode::Full {
            project: "unattended".into(),
        };
        assert_eq!(
            p.allocate("node", &history, &mut work).unwrap().project,
            "unattended"
        );
        assert_eq!(work["covered"].share, 0.0);
        work.remove("unattended");
        assert!(p.allocate("node", &history, &mut work).is_none());
        p.projects = Mode::Weighted {
            shares: Map::from([("unattended".into(), 99), ("covered".into(), 1)]),
        };
        let t = p.allocate("node", &history, &mut work).unwrap();
        assert_eq!(t.project, "covered");
        assert_eq!(t.history, history);
        assert_eq!(work["covered"].share, 1.0);
    }

    #[test]
    fn waiting_improves_priority_without_turning_work_into_an_incident() {
        let mix = Mix::default();
        assert_eq!(mix.points(Evolution, TIER - 1), 1);
        assert_eq!(mix.points(Evolution, TIER), 3);
        assert_eq!(mix.points(Evolution, 2 * TIER), 8);
        assert_eq!(mix.points(Evolution, u64::MAX), 16);
        assert_eq!(mix.points(Critical, u64::MAX), 100);
        assert_eq!(
            Mix {
                evolution: 90,
                ..mix
            }
            .points(Evolution, 3 * TIER),
            90
        );
    }

    #[test]
    fn invalid_rules_fail_closed() {
        assert!(
            Mode::Weighted { shares: Map::new() }
                .validate(|_| true)
                .is_err()
        );
        for n in [0, 101, u16::MAX] {
            assert!(
                Mode::Weighted {
                    shares: Map::from([("one".into(), n)])
                }
                .validate(|_| true)
                .is_err()
            );
            assert!(
                Mix {
                    critical: n,
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            Mode::Full {
                project: "no".into()
            }
            .validate(|_| false)
            .is_err()
        );
        assert!(
            serde_json::from_str::<Mode>(r#"{"mode":"full","project":"one","extra":5}"#).is_err()
        );
    }
}
