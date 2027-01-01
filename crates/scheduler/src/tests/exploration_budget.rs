use super::*;
use crate::exploration::{Budget, Choice, Offers};

#[test]
fn preserve_funding_route_scarcity_and_independent_review_seats() {
    let (a, cap, t) = fixtures();
    let mut view = View::default();
    view.tasks.insert(t.id.clone(), t.clone());
    let path = ReviewPath {
        eligible: 2,
        required: 2,
        validator: true,
        families: true,
        groups: true,
        adjusted: false,
    };
    let included = Funding {
        route: Route::Included,
        scarcity: 300,
    };
    let metered = Funding {
        route: Route::Metered,
        scarcity: 0,
    };
    for (base, alternate, review, allowed) in [
        (Funding::LOCAL, included, path, false),
        (included, Funding::LOCAL, path, false),
        (metered, metered, path, false),
        (
            included,
            Funding {
                scarcity: 301,
                ..included
            },
            path,
            false,
        ),
        (
            included,
            included,
            ReviewPath {
                eligible: 1,
                ..path
            },
            false,
        ),
        (
            included,
            included,
            ReviewPath {
                validator: false,
                ..path
            },
            false,
        ),
        (
            included,
            included,
            ReviewPath {
                families: false,
                ..path
            },
            false,
        ),
        (
            included,
            Funding {
                scarcity: 299,
                ..included
            },
            path,
            true,
        ),
        (Funding::LOCAL, Funding::LOCAL, path, true),
    ] {
        let mut offers = Offers::new(&view, Some(9));
        let mut bids = offers.queue(|slot| {
            let mut first = score(&view, &t, &a, &cap, 200, slot).unwrap();
            first.funding = base;
            first.review_path = Some(path);
            let mut second = first.clone();
            second.agent = "alternate".into();
            second.funding = alternate;
            second.review_path = Some(review);
            if slot == 9 {
                vec![second, first]
            } else {
                vec![first, second]
            }
        });
        let picked = offers.choose(&t.id, bids.iter().map(|b| &b.agent));
        assert_eq!(
            matches!(picked,Some(Choice::Sample{bid,..}) if bid.agent=="alternate"),
            allowed
        );
        offers.preview(&mut bids);
        assert_eq!(bids[0].agent == "alternate", allowed);
        assert_eq!(bids[0].exploring, allowed);
    }
}

#[test]
fn earned_draws_never_exceed_tenth_of_eligible_starts_on_any_node_or_prefix() {
    let mut budgets = [Budget::default(); 4];
    let mut starts = [0; 4];
    let mut draws = [0; 4];
    for turn in 0..1000 {
        let n = (turn * 37 % 19) % 4;
        let b = &mut budgets[n];
        let draw = b.ticket().filter(|_| turn % 3 != 0);
        if let Some(token) = draw {
            assert_eq!(token, draws[n] * 10 + 9);
            draws[n] += 1;
        }
        assert!(b.started(draw));
        starts[n] += 1;
        if draw.is_some() {
            let current = *b;
            assert!(!b.started(draw));
            assert_eq!(*b, current);
        }
        assert!(10 * draws[n] <= starts[n]);
        assert!(10 * draws.iter().sum::<u64>() <= starts.iter().sum::<u64>());
        *b = serde_json::from_slice(&serde_json::to_vec(b).unwrap()).unwrap();
    }
    assert!(draws.iter().sum::<u64>() >= 85);
}

#[test]
fn preview_reorders_only_one_competitive_task_using_free_authors() {
    let (agent, cap, task) = fixtures();
    let mut view = View::default();
    for key in ["a", "b", "c", "d"] {
        let mut t = task.clone();
        t.id = key.into();
        if key == "a" {
            t.work.risk = Risk::High
        }
        if key == "b" {
            t.work.needs.difficulty = 4
        }
        view.tasks.insert(t.id.clone(), t);
    }
    let agents: Vec<_> = (0..3)
        .map(|m| {
            let mut a = agent.clone();
            a.model = format!("model{m}");
            a
        })
        .collect();
    let mut b = Budget::default();
    for _ in 0..9 {
        assert!(b.started(None))
    }
    let mut pass = Offers::new(&view, b.ticket());
    let mut bids = pass.queue(|slot| {
        let mut bids = vec![];
        for t in view.tasks.values() {
            for a in &agents {
                bids.push(score(&view, t, a, &cap, 200, slot).unwrap());
            }
        }
        order(&mut bids);
        bids
    });
    let held = agents[0].id();
    bids.retain(|b| b.agent != held);
    let free = bids.iter().filter(|b| b.task == "c").map(|b| &b.agent);
    assert!(pass.choose("a", free.clone()).is_none());
    assert!(pass.choose("b", free.clone()).is_none());
    assert!(pass.choose("c", free.clone().take(1)).is_none());
    let Choice::Sample { ticket, bid } = pass.choose("c", free).unwrap() else {
        panic!()
    };
    assert_eq!(ticket, 9);
    let expected = bid.clone();
    let original = bids.clone();
    pass.preview(&mut bids);
    assert_eq!(bids.iter().find(|b| b.task == "c"), Some(&expected));
    assert_eq!(bids.iter().filter(|b| b.exploring).count(), 2);
    for (old, new) in original.iter().zip(&bids) {
        assert_eq!(old.task, new.task);
        assert_ne!(new.agent, held);
        if old.task != "c" {
            assert_eq!(old, new)
        }
    }
    assert!(pass.ticket().is_none());
    assert_eq!(b.ticket(), Some(9));
}
