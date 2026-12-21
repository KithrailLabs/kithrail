//! Ordering within each ready queue. Focus selects a project and kind of
//! work before comparing its plans, bids, reviews and other eligible steps.
use kithrail_core::{Objective, Priority, Task, View};
use std::cmp::Reverse;

pub(super) const TIER: u64 = 12 * 60 * 60;
const CRITICAL: u64 = 6 * TIER;

// The derived ordering is intentional. Higher values run first. Use typed
// tie breakers so a score cannot spill into the next priority or step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WorkStep {
    Plan { preferred: bool },
    Implement { score: u32 },
    Assist,
    Review { weight: u32 },
    Validate,
    Publish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DispatchRank {
    Discover,
    RetryConnection,
    // Additional models on an account that already covers their roles.
    ExpandRoster,
    Work {
        urgency: u64,
        submitted: Reverse<u64>,
        step: WorkStep,
        priority: Priority,
    },
    Connect,
    // A lost merge response must be reconciled before expanding the team.
    ReconcilePublication,
}

impl DispatchRank {
    pub fn work(objective: &Objective, at: u64, step: WorkStep) -> Self {
        Self::Work {
            urgency: waiting(objective.priority, objective.created, at),
            submitted: Reverse(objective.created),
            step,
            priority: objective.priority,
        }
    }

    /// Setup and publication recovery do not spend a work allocation.
    pub fn queue(self) -> Option<(Priority, u64)> {
        match self {
            Self::Work {
                priority,
                submitted,
                ..
            } => Some((priority, submitted.0)),
            Self::Discover => Some((Priority::Improvement, u64::MAX)),
            _ => None,
        }
    }
}

fn waiting(priority: Priority, since: u64, at: u64) -> u64 {
    let age = at.saturating_sub(since);
    let level: u64 = match priority {
        Priority::Critical => return CRITICAL + age.min(TIER),
        Priority::Directed => 4,
        Priority::Dependency => 3,
        Priority::Improvement => 2,
        Priority::Evolution => 1,
    };
    (level * TIER).saturating_add(age).min(CRITICAL - 1)
}

pub fn urgency(task: &Task, at: u64) -> u64 {
    waiting(task.priority, task.created, at)
}

// A plan can arrive long after the request. Carry its waiting time into
// bidding and the rest of the workflow, but never across a revision.
pub(super) fn bid_urgency(view: &View, task: &Task, at: u64) -> u64 {
    match view.objectives.get(&task.objective) {
        Some(o) if o.revision == task.revision => waiting(o.priority, o.created, at),
        _ => urgency(task, at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Priority::*;
    use WorkStep::*;

    fn rank(priority: Priority, created: u64, step: WorkStep) -> DispatchRank {
        DispatchRank::work(
            &Objective {
                id: "goal".into(),
                title: "A train route".into(),
                priority,
                revision: 1,
                created,
                planned: false,
            },
            10 * TIER,
            step,
        )
    }

    #[test]
    fn critical_work_survives_a_stream_of_plans_and_reviews() {
        let fresh = 10 * TIER;
        let start = Implement { score: 0 };
        let plan = Plan { preferred: true };
        let strongest = Review { weight: u32::MAX };
        for competing in [
            plan,
            Implement { score: u32::MAX },
            Assist,
            strongest,
            Validate,
            Publish,
        ] {
            assert!(rank(Critical, fresh, start) > rank(Directed, 0, competing));
            assert!(rank(Directed, fresh, start) > rank(Dependency, fresh, competing));
            assert!(rank(Dependency, fresh, start) > rank(Improvement, fresh, competing));
            assert!(rank(Improvement, fresh, start) > rank(Evolution, fresh, competing));
        }
        // A new critical request also outranks a routine implementation.
        assert!(rank(Critical, fresh, plan) > rank(Directed, fresh, start));
        assert!(rank(Directed, fresh, start) > rank(Directed, fresh, plan));
        assert!(rank(Directed, fresh, Validate) > rank(Directed, fresh, strongest));
        assert!(rank(Directed, fresh, strongest) > rank(Directed, fresh, start));
    }

    #[test]
    fn older_work_gets_a_turn_even_after_the_age_cap() {
        let plan = Plan { preferred: false };
        let fresh = 10 * TIER;
        assert!(rank(Evolution, fresh - 3 * TIER, plan) > rank(Directed, fresh, Publish));
        assert!(rank(Evolution, 0, plan) > rank(Directed, 1, Publish));
        assert!(rank(Critical, 0, plan) > rank(Critical, 1, Publish));
        assert_eq!(waiting(Directed, u64::MAX, 10), 4 * TIER);
        assert_eq!(waiting(Evolution, 0, u64::MAX), CRITICAL - 1);
        assert_eq!(waiting(Critical, 0, u64::MAX), CRITICAL + TIER);
    }

    #[test]
    fn equal_work_preserves_preferences_and_operational_holds() {
        let same = |step| rank(Directed, 500, step);
        assert!(same(Plan { preferred: true }) > same(Plan { preferred: false }));
        assert!(same(Implement { score: 3 }) > same(Implement { score: 1 }));
        assert!(same(Review { weight: 3 }) > same(Review { weight: 1 }));
        assert!(DispatchRank::ReconcilePublication > DispatchRank::Connect);
        assert!(DispatchRank::Connect > rank(Critical, 0, Publish));
        assert!(rank(Evolution, 10 * TIER, Plan { preferred: false }) > DispatchRank::ExpandRoster);
        assert!(DispatchRank::ExpandRoster > DispatchRank::RetryConnection);
        assert!(DispatchRank::RetryConnection > DispatchRank::Discover);
    }
}
