//! Compare project outcomes to the local calls spent in the same role.
//! These are cumulative observations, never a billing receipt or a budget.
//! Keep this projection out of the ledger and replicated project history.
use super::*;
use kithrail_scheduler::Experience;
use kithrail_store::ModelUsage;

#[derive(Serialize)]
pub(super) struct Row<'a> {
    #[serde(flatten)]
    usage: &'a ModelUsage,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcomes: Option<OutcomesPerCall>,
}

#[derive(Serialize)]
struct OutcomesPerCall {
    kind: &'static str,
    successful: u64,
    assessed: u64,
    per_100_calls: Option<f64>,
    tokens_per_success: Option<f64>,
}

#[cfg(test)]
fn measure(node: &str, usage: &ModelUsage, history: &Map<Experience>) -> Option<OutcomesPerCall> {
    measure_for(node, usage, history, None)
}

fn measure_for(
    node: &str,
    usage: &ModelUsage,
    history: &Map<Experience>,
    known: Option<&Map<Agent>>,
) -> Option<OutcomesPerCall> {
    if usage.agent != Agent::identity(node, &usage.provider, &usage.model)
        && !known.and_then(|v| v.get(&usage.agent)).is_some_and(|a| {
            a.node == node
                && a.provider == usage.provider
                && a.model == usage.model
                && a.id() == usage.agent
        })
    {
        return None;
    }
    // Use only individual experience. Family and version priors may include
    // another computer. Reopening a change or disputing a reproduced finding
    // changes the numerator when the signed history is projected again.
    let s = &history.get(&usage.agent)?.personal;
    let (kind, successful, assessed) = match usage.activity.as_str() {
        Operation::IMPLEMENTING => ("implementation", s.accepted, s.attempts),
        Operation::REVIEWING => ("review", s.accurate, s.reviews),
        _ => return None,
    };
    // Calls include failed and interrupted invocations, setup and planning
    // have separate rows. Never manufacture a rate without an assessed
    // outcome, or when older project history exceeds the local sample.
    let comparable = assessed > 0 && successful <= assessed && assessed <= usage.calls;
    Some(OutcomesPerCall {
        kind,
        successful,
        assessed,
        per_100_calls: comparable.then(|| 100. * successful as f64 / usage.calls as f64),
        tokens_per_success: (comparable && successful > 0 && usage.unreported == 0)
            .then(|| (usage.input as f64 + usage.output as f64) / successful as f64),
    })
}

pub(super) fn report<'a>(
    node: &str,
    usage: &'a [ModelUsage],
    history: &Map<Experience>,
    known: Option<&Map<Agent>>,
) -> Vec<Row<'a>> {
    usage
        .iter()
        .map(|sample| Row {
            usage: sample,
            outcomes: measure_for(node, sample, history, known),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (ModelUsage, Map<Experience>) {
        let agent = Agent::identity("here", "local", "example");
        let usage = ModelUsage {
            provider: "local".into(),
            agent: agent.clone(),
            model: "example".into(),
            activity: Operation::IMPLEMENTING.into(),
            calls: 8,
            interruptions: 2,
            failures: 1,
            input: 600,
            output: 200,
            ..Default::default()
        };
        let mut stats = Experience::default();
        stats.personal.attempts = 4;
        stats.personal.accepted = 2;
        stats.personal.reviews = 3;
        stats.personal.accurate = 1;
        stats.family.accepted = 100;
        stats.version.accurate = 40;
        (usage, Map::from([(agent, stats)]))
    }

    #[test]
    fn all_calls_count_but_only_assessed_personal_results_contribute() {
        let (mut u, mut history) = sample();
        let data = json!(report("here", &[u.clone()], &history, None));
        assert_eq!(data[0]["calls"], 8);
        assert_eq!(data[0]["outcomes"]["per_100_calls"], 25.);
        assert_eq!(data[0]["outcomes"]["tokens_per_success"], 400.);
        history.get_mut(&u.agent).unwrap().personal.accepted = 1;
        let updated = measure("here", &u, &history).unwrap();
        assert_eq!((updated.successful, updated.assessed), (1, 4));
        assert_eq!(updated.per_100_calls, Some(12.5));
        u.activity = Operation::REVIEWING.into();
        let review = measure("here", &u, &history).unwrap();
        assert_eq!((review.successful, review.assessed), (1, 3));
        assert_eq!(review.tokens_per_success, Some(800.));
        history.get_mut(&u.agent).unwrap().personal.accurate = 0;
        let updated = measure("here", &u, &history).unwrap();
        assert_eq!(updated.per_100_calls, Some(0.));
        assert_eq!(updated.tokens_per_success, None);
    }

    #[test]
    fn partial_telemetry_and_unrelated_work_cannot_imply_free_results() {
        let (mut u, mut history) = sample();
        assert!(measure("other", &u, &history).is_none());
        assert!(measure("here", &u, &Map::new()).is_none());
        u.unreported = 1;
        let m = measure("here", &u, &history).unwrap();
        assert_eq!(m.per_100_calls, Some(25.));
        assert_eq!(m.tokens_per_success, None);
        u.unreported = 0;
        for n in [0, 1, 3] {
            u.calls = n;
            let m = measure("here", &u, &history).unwrap();
            assert_eq!((m.per_100_calls, m.tokens_per_success), (None, None));
        }
        u.calls = 8;
        history.get_mut(&u.agent).unwrap().personal = Default::default();
        assert!(
            measure("here", &u, &history)
                .unwrap()
                .per_100_calls
                .is_none()
        );
        u.activity = Operation::Connect.label().into();
        let data = json!(report("here", &[u], &history, None));
        assert!(data[0].get("outcomes").is_none());
    }
}
