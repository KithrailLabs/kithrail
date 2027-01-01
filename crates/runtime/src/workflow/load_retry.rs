//! Local CPU/GPU pressure is evidence about this attempt's timing, never
//! a failed model grade. The scheduler expires these entries on every pass.
use super::*;

/// One quiet interval is usually enough. If the same job keeps reloading
/// a model and getting cancelled, let unrelated work use the next interval.
/// Only the exact job key blocks dispatch. Its marker explains the delay.
pub(super) fn pause(delays: &mut Map<u64>, key: &str, at: u64) {
    let recent = delays.insert(format!("{key}/load-history"), at.saturating_add(900));
    let seconds = if recent.is_some_and(|t| t > at) {
        90
    } else {
        45
    };
    let until = at.saturating_add(seconds);
    let hold = delays.entry(key.to_owned()).or_default();
    if until > *hold {
        *hold = until;
        delays.insert(format!("{key}/load-hold"), until);
    }
}

pub(crate) fn interrupted_connection(delays: &mut Map<u64>, binding: &str, key: &str, at: u64) {
    let rank = delays
        .entry(format!("interrupted-connect/{binding}"))
        .or_default();
    let repeated = *rank > at;
    *rank = (*rank).max(at.saturating_add(120));
    if repeated {
        pause(delays, key, at);
    }
}

pub(crate) fn until(delays: &Map<u64>, key: &str, at: u64) -> Option<u64> {
    let until = *delays.get(key)?;
    (until > at && delays.get(&format!("{key}/load-hold")) == Some(&until)).then_some(until)
}

pub(crate) fn completed(delays: &mut Map<u64>, job: &Job) {
    if !job.local() {
        return;
    }
    let key = &job.key;
    match &job.op {
        Operation::Review { .. } => {
            delays.remove(&format!("review-interrupt/{key}"));
            delays.remove(&format!("review-alternate/{key}"));
        }
        Operation::Connect => {
            if let Some(id) = job.binding_id() {
                delays.remove(&format!("interrupted-connect/{id}"));
            }
        }
        _ => return,
    }
    if until(delays, key, 0).is_some() {
        delays.remove(key);
    }
    delays.remove(&format!("{key}/load-hold"));
    delays.remove(&format!("{key}/load-history"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_local_connections_back_off_without_a_provider_hold() {
        let mut delays = Map::new();
        let key = "rail/connect/worker";
        interrupted_connection(&mut delays, "worker", key, 100);
        assert_eq!(until(&delays, key, 100), None);
        assert!(!delays.contains_key(key));
        interrupted_connection(&mut delays, "worker", key, 125);
        assert_eq!(until(&delays, key, 126), Some(170));
        assert_eq!(until(&delays, key, 170), None);
        assert!(!delays.contains_key("provider/worker"));
        assert!(!delays.contains_key("rail/connect/other"));
        assert!(!delays.contains_key("other/connect/worker"));
        interrupted_connection(&mut delays, "worker", key, 180);
        assert_eq!(until(&delays, key, 181), Some(270));
        interrupted_connection(&mut delays, "worker", key, 275);
        assert_eq!(until(&delays, key, 276), Some(365));
        delays.retain(|_, deadline| *deadline > 1200);
        assert!(delays.is_empty());
        interrupted_connection(&mut delays, "worker", key, 1200);
        assert!(!delays.contains_key(key));
    }

    #[test]
    fn only_the_third_generation_interruption_delays_the_same_reviewer() {
        let mut delays = Map::new();
        let key = "rail/review/one/worker";
        for at in [1, 16] {
            review_retry::interrupted(&mut delays, key, at);
            assert!(!delays.contains_key(key));
        }
        review_retry::interrupted(&mut delays, key, 32);
        assert_eq!(until(&delays, key, 33), Some(77));
        assert!(!delays.contains_key("rail/review/two/worker"));
        assert!(!delays.contains_key("rail/review/one/other"));
        // A later explicit hold cannot be shortened or labelled as load.
        delays.insert(key.into(), 1000);
        review_retry::interrupted(&mut delays, key, 120);
        assert_eq!(delays[key], 1000);
        assert_eq!(until(&delays, key, 120), None);
    }
}
