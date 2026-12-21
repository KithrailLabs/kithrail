//! Short-lived scheduling preference on one node. No vote, provider hold or
//! model grade is produced by an interrupted generation.
use super::*;

pub(crate) fn interrupted(delays: &mut Map<u64>, key: &str, at: u64) {
    // Job keys bind the project, proposal and individual reviewer. Let the
    // first interruption resume normally, including its private checks.
    let last = delays.insert(format!("review-interrupt/{key}"), at.saturating_add(1800));
    if last.is_some_and(|deadline| deadline > at) {
        delays.insert(format!("review-alternate/{key}"), at.saturating_add(900));
    }
}

fn eligible(job: &Job) -> bool {
    matches!(job.op, Operation::Review { .. })
        && job.local()
        && job
            .provider
            .as_ref()
            .is_some_and(|p| p.binding().payment == Payment::Free)
}

/// Called after project and priority selection, with only the bids which
/// passed permission, independence, resource and concurrency checks. Keep
/// the chosen task and its frozen vote weights. Never switch billing routes.
pub(crate) fn prefer_available(
    choices: &[(DispatchRank, Job)],
    index: usize,
    delays: &Map<u64>,
    at: u64,
) -> usize {
    let first = &choices[index].1;
    let interrupted = |job: &Job| {
        delays
            .get(&format!("review-alternate/{}", job.key))
            .is_some_and(|deadline| *deadline > at)
    };
    if !eligible(first) || !interrupted(first) {
        return index;
    }
    let Operation::Review { candidate } = &first.op else {
        return index;
    };
    let limit = first.load(None);
    choices
        .iter()
        .position(|(_, other)| {
            other.project == first.project
                && other.task == first.task
                && other.epoch == first.epoch
                && other.spec == first.spec
                && other.agent != first.agent
                && matches!(&other.op, Operation::Review { candidate: id } if id == candidate)
                && eligible(other)
                && !interrupted(other)
                && limit.fits(other.load(None))
        })
        .unwrap_or(index)
}
