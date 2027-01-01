//! One local project can spend at most one draw per nine ordinary, eligible
//! starts. Remote observations inform quality, never the local draw balance.
use super::{Bid, Funding, Id, Map, ReviewPath, Risk, Route, Task, View};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    ordinary: u8,
    used: u64,
}

impl Budget {
    /// Retain at most one opportunity. A long pause cannot fund a burst.
    /// The slot only seeds the existing deterministic Thompson sampler.
    pub fn ticket(self) -> Option<u64> {
        (self.ordinary == 9).then_some(())?;
        self.used.checked_mul(10)?.checked_add(9)
    }

    /// Commit this only with a successful first Start. Refuse a stale,
    /// replayed or unearned ticket instead of treating it as ordinary.
    pub fn started(&mut self, ticket: Option<u64>) -> bool {
        if let Some(id) = ticket {
            if self.ticket() != Some(id) {
                return false;
            }
            self.ordinary = 0;
            self.used += 1;
        } else {
            self.ordinary = self.ordinary.saturating_add(1).min(9);
        }
        true
    }
}

fn easy(t: &Task) -> bool {
    t.work.risk == Risk::Routine && t.work.needs.difficulty <= 3
}

/// A pre-start lease loss does not count as work. A retry, handoff or
/// reopened task cannot earn another opportunity. After an objective
/// actually starts, steering it again does not refresh its eligibility.
pub fn fresh(view: &View, task: &Task) -> bool {
    easy(task)
        && !view.attempts.values().filter(|a| a.started).any(|a| {
            a.task == task.id
                || view.tasks.get(&a.task).is_some_and(|old| {
                    old.objective == task.objective && old.revision < task.revision
                })
        })
}

#[derive(Clone, Copy)]
struct Terms {
    funding: Funding,
    review: Option<ReviewPath>,
}

impl Terms {
    /// Sampling must not switch a free assignment to a subscription, use
    /// metered calls, put extra pressure on a scarce quota, or take a seat
    /// the ordinary author would have preserved for independent review.
    fn allows(self, other: Self) -> bool {
        self.funding.route != Route::Metered
            && self.funding.route == other.funding.route
            && other.funding.scarcity <= self.funding.scarcity
            && self.review.is_none_or(|prior| {
                other.review.is_some_and(|next| {
                    next.eligible >= prior.eligible.min(prior.required)
                        && (!prior.validator || next.validator)
                        && (!prior.families || next.families)
                })
            })
    }
}

/// Ordinary scores decide the project, priority and task. An earned draw
/// can only reorder the remaining eligible authors of that exact task.
pub struct Offers {
    fresh: BTreeSet<Id>,
    ticket: Option<u64>,
    terms: Map<Map<Terms>>,
    samples: Map<Vec<Bid>>,
}

#[derive(Debug)]
pub enum Choice<'a> {
    Ordinary,
    Sample { ticket: u64, bid: &'a Bid },
}

impl Offers {
    pub fn new(view: &View, ticket: Option<u64>) -> Self {
        let mut started = BTreeSet::new();
        let mut revised = BTreeSet::new();
        for a in view.attempts.values().filter(|a| a.started) {
            started.insert(&a.task);
            if let Some(t) = view.tasks.get(&a.task)
                && view
                    .objectives
                    .get(&t.objective)
                    .is_some_and(|o| o.revision > t.revision)
            {
                revised.insert(&t.objective);
            }
        }
        let fresh = view
            .tasks
            .values()
            .filter(|t| {
                !t.cancelled
                    && t.accepted.is_none()
                    && easy(t)
                    && !started.contains(&t.id)
                    && !revised.contains(&t.objective)
            })
            .map(|t| t.id.clone())
            .collect();
        Self {
            fresh,
            ticket,
            terms: Map::new(),
            samples: Map::new(),
        }
    }

    /// Both rankings must use the same holds, review preservation and
    /// priority filter. Each call contributes one disjoint priority group.
    pub fn queue(&mut self, mut rank: impl FnMut(u64) -> Vec<Bid>) -> Vec<Bid> {
        let ordinary = rank(0);
        let mut competition = false;
        for b in ordinary.iter().filter(|b| self.fresh.contains(&b.task)) {
            let pool = self.terms.entry(b.task.clone()).or_default();
            pool.insert(
                b.agent.clone(),
                Terms {
                    funding: b.funding,
                    review: b.review_path,
                },
            );
            competition |= pool.len() > 1;
        }
        if let Some(ticket) = self.ticket
            && competition
        {
            for bid in rank(ticket) {
                if bid.exploring && self.fresh.contains(&bid.task) {
                    self.samples.entry(bid.task.clone()).or_default().push(bid);
                }
            }
        }
        ordinary
    }

    pub fn defer(&mut self) {
        self.ticket = None;
        self.samples.clear();
    }

    pub fn ticket(&self) -> Option<u64> {
        self.ticket
    }

    fn comparable<'a>(
        &self,
        task: &str,
        mut remaining: impl Iterator<Item = &'a Id>,
    ) -> Option<BTreeSet<&'a Id>> {
        let terms = self.terms.get(task)?;
        let first = remaining.next()?;
        let base = terms.get(first)?;
        let free: BTreeSet<_> = std::iter::once(first)
            .chain(remaining)
            .filter(|id| terms.get(*id).is_some_and(|other| base.allows(*other)))
            .collect();
        (free.len() >= 2).then_some(free)
    }

    /// Pass authors in ordinary rank order after binding, account, project
    /// and capacity filters. A forced assignment earns no credit.
    pub fn choose<'a>(
        &self,
        task: &str,
        remaining: impl Iterator<Item = &'a Id>,
    ) -> Option<Choice<'_>> {
        let free = self.comparable(task, remaining)?;
        if let Some(ticket) = self.ticket
            && let Some(all) = self.samples.get(task)
            && let Some(bid) = all.iter().find(|b| free.contains(&b.agent))
        {
            return Some(Choice::Sample { ticket, bid });
        }
        Some(Choice::Ordinary)
    }

    /// Show at most one prospective draw across the visible queues. Its
    /// authors keep the same task positions and all other scores stay plain.
    pub fn preview(&mut self, bids: &mut [Bid]) {
        if self.ticket.is_none() {
            return;
        }
        let mut groups: Map<Vec<usize>> = Map::new();
        for (i, b) in bids.iter().enumerate() {
            if self.samples.contains_key(&b.task) {
                groups.entry(b.task.clone()).or_default().push(i);
            }
        }
        let Some((task, indices, free)) = groups
            .iter()
            .filter_map(|(task, indices)| {
                let free = self.comparable(task, indices.iter().map(|&i| &bids[i].agent))?;
                Some((
                    task,
                    indices,
                    free.into_iter().cloned().collect::<BTreeSet<_>>(),
                ))
            })
            .min_by_key(|(_, indices, _)| indices[0])
        else {
            return;
        };
        let ranked = self.samples[task]
            .iter()
            .filter(|b| free.contains(&b.agent));
        let mut ranked = ranked.cloned();
        for &i in indices {
            if free.contains(&bids[i].agent)
                && let Some(next) = ranked.next()
            {
                bids[i] = next;
            }
        }
        self.defer();
    }
}
