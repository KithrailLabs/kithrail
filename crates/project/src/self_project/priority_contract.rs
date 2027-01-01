// The installed application supplies this integration test to the guest.
// Exercise only the scheduler's public ordering API.
use kithrail_core::{Objective, Priority};
use kithrail_scheduler::{DispatchRank, WorkStep};

#[test]
fn required_scheduler_priority_order() {
    use Priority::*;
    use WorkStep::*;

    const NOW: u64 = 7 * 24 * 3600;
    let rank = |priority, created, step| {
        DispatchRank::work(
            &Objective {
                id: "target".into(),
                title: "Work in the selected queue".into(),
                priority,
                revision: 1,
                created,
                planned: false,
            },
            NOW,
            step,
        )
    };
    let start = Plan { preferred: false };
    // A stronger step cannot reverse fresh priorities or crowd out critical work.
    for [higher, lower] in [
        [Critical, Directed],
        [Directed, Dependency],
        [Dependency, Improvement],
        [Improvement, Evolution],
    ] {
        assert!(
            rank(higher, NOW, start) > rank(lower, NOW, Publish),
            "{higher:?} must precede {lower:?} in a fresh queue"
        );
    }
    assert!(rank(Critical, NOW, start) > rank(Directed, 0, Publish));

    // Age closes the gap after three 12-hour tiers. Oldest wins at saturation.
    assert!(rank(Evolution, NOW - 36 * 3600, start) > rank(Directed, NOW, Publish));
    assert!(rank(Evolution, 0, start) > rank(Directed, 1, Publish));
    assert!(rank(Critical, 0, start) > rank(Critical, 1, Publish));

    let same = |step| rank(Directed, NOW, step);
    let steps = [
        start,
        Plan { preferred: true },
        Implement { score: u32::MAX },
        Assist,
        Review { weight: u32::MAX },
        Validate,
        Publish,
    ];
    for pair in steps.windows(2) {
        assert!(same(pair[0]) < same(pair[1]), "step order for {pair:?}");
    }
}
