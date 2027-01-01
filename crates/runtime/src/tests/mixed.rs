//! The same screened issue, correction, suggestion and direct request as the
//! publication trial. Only the provider replies, statements and forge are fake.
use super::*;
use kithrail_providers::CodexStatus;
use kithrail_store::{Allowance, Exposure};

const METERED: &str = "fixture-metered";
const SHARED: &str = "fixture-window";
const INCLUDED: &str = "fixture-included";
const OPENING: &str = "fixture/mixed-opening";

#[tokio::test(flavor = "multi_thread", worker_threads = 5)]
#[ignore = "private guests, three loopback peers and four scripted provider routes"]
async fn mixed_team_keeps_working_with_an_unsettled_planner() -> Result<()> {
    correction_trial(Exercise::Mixed).await
}

fn window(rt: &Runtime, used: u64) -> Result<()> {
    rt.observe_limits(
        SHARED,
        &CodexStatus {
            authenticated: true,
            included: true,
            primary: Some(used),
            ..Default::default()
        },
    )
}

pub(super) fn bindings(rt: &Runtime, project: &str, index: usize) -> Result<Map<Binding>> {
    // No alias here can trigger the real account refresh. The executables
    // do not exist, and the fixture substitutes every adapter before run().
    let (endpoint, account, roles): (_, _, &[&str]) = match index {
        0 => (Endpoint::Claude, METERED, &["plan"]),
        1 => {
            window(rt, 100)?;
            (
                Endpoint::Codex {
                    executable: rt.home.join("no-codex"),
                    home: rt.home.join("empty"),
                },
                SHARED,
                &["plan", "review"],
            )
        }
        _ => (
            Endpoint::Cursor {
                node: rt.home.join("no-node"),
                adapter: rt.home.join("empty"),
            },
            INCLUDED,
            &["review"],
        ),
    };
    let mut result = Map::new();
    let expires = now() + 3600;
    let payment = if account == METERED {
        result.insert("local".into(), local(project, &["implement"]));
        Payment::HardCap {
            account: account.into(),
            non_reloading: true,
            calls_per_statement: 2,
            ceiling_micros: 900,
            expires,
        }
    } else {
        Payment::Included {
            account: account.into(),
            overages_disabled: true,
            expires,
        }
    };
    let allowance = Allowance {
        capacity: 12,
        cap_micros: if account == METERED { 900 } else { 0 },
        ..Default::default()
    };
    let kind = endpoint.kind();
    if account == METERED {
        rt.authorize(
            Source {
                provider: kind.into(),
                account: account.into(),
            },
            payment.clone(),
            allowance,
            true,
        )?;
    } else {
        rt.db.configure_allowance(account, allowance)?;
    }
    result.insert(
        kind.into(),
        Binding {
            generation: None,
            id: kind.into(),
            // Exercise the production included-model gate before replacing
            // the transport. An invented ID is intentionally ineligible.
            model: if kind == "cursor" {
                "composer-2.5".into()
            } else {
                format!("fixture-{kind}")
            },
            family: kind.into(),
            endpoint,
            payment,
            ..local(project, roles)
        },
    );
    if account != METERED {
        // Capture before run() can dispatch either introduction. The Cursor
        // peer may spend its first call while the Codex reading is exhausted.
        let opening = rt.db.allowance(account)?;
        let eligible = exposure(&rt.db, &result[kind], false).is_ok();
        ensure!(
            eligible == (account == INCLUDED),
            "unexpected opening route"
        );
        rt.db.set_local(OPENING, &(opening, eligible))?;
    }
    Ok(result)
}

fn hold(rt: &Runtime) -> Result<Id> {
    let ledger = rt.db.allowance(METERED)?;
    ensure!(
        ledger.outstanding.len() == 1,
        "expected exactly one pending charge"
    );
    let (key, cost) = ledger.outstanding.first_key_value().unwrap();
    ensure!(
        cost.units == 2
            && cost.micros == 900
            && ledger.available(now(), true).micros == 0
            && ledger.batch.is_some_and(|batch| batch.completed == 2),
        "the full remaining cap must stay reserved"
    );
    ensure!(
        exposure(&rt.db, &rt.settings().bindings["claude"], true).is_err(),
        "even directed work must respect an unsettled charge"
    );
    Ok(key.clone())
}

pub(super) async fn check_admission(peers: &[Arc<Runtime>], project: &str) -> Result<()> {
    let owner = &peers[0];
    let backup = &peers[1];
    // The two-call grant covers the introduction and issue plan. No owner
    // action or inferred charge stands between them.
    while owner.db.view(project)?.tasks.is_empty() {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    hold(owner)?;
    ensure!(
        backup.db.account_usage(SHARED)?.tokens.calls == 0,
        "first plan must use the metered account alone"
    );
    window(backup, 0)?;
    for (peer, id) in [(&peers[1], "codex"), (&peers[2], "cursor")] {
        exposure(&peer.db, &peer.settings().bindings[id], false)
            .with_context(|| format!("{id} reviewer must have an eligible included route"))?;
    }
    println!("first plan held for reconciliation, included planner available after fresh reading");
    Ok(())
}

// Compare reviews at publication to the original routine budget of each
// included account that passed check_admission. This fixture has one binding
// per included account, even when the same binding plans and reviews.
fn allowance_yield(peers: &[Arc<Runtime>], view: &View) -> Result<Value> {
    let mut accounts = std::collections::BTreeSet::new();
    let mut rows = Vec::new();
    for (rt, provider, alias) in [
        (&peers[1], "codex", SHARED),
        (&peers[2], "cursor", INCLUDED),
    ] {
        let settings = rt.settings();
        let b = &settings.bindings[provider];
        let Payment::Included {
            account,
            overages_disabled: true,
            ..
        } = &b.payment
        else {
            bail!("expected a capped included account")
        };
        ensure!(
            settings.bindings.len() == 1 && account == alias && accounts.insert(account.clone()),
            "ambiguous included account"
        );
        let (opening, eligible): (Allowance, bool) = rt
            .db
            .local(OPENING)?
            .context("missing pre-dispatch allowance")?;
        let final_ledger = rt.db.allowance(account)?;
        let at = now();
        let routine = opening.available(at, false).units;
        // With no reset, the reserve is constant. Only consumption is allowed
        // to differ between the pre-dispatch snapshot and the final ledger.
        ensure!(
            opening.reset.is_none()
                && opening.spent == 0
                && opening.outstanding.is_empty()
                && opening.pending_work.is_empty()
                && opening.cap_micros == 0
                && final_ledger.spent <= routine
                && final_ledger
                    == Allowance {
                        spent: final_ledger.spent,
                        ..opening.clone()
                    },
            "allowance changed during the fixture"
        );
        let reviewer = crate::workflow::identity(&rt.db.identity().id(), b);
        let reviews = view
            .publication_order
            .iter()
            .filter(|key| {
                let c = &view.candidates[*key];
                c.published && !c.reopened && view.review_accuracy(c, &reviewer) == Some(true)
            })
            .count();
        ensure!(
            reviews == view.publication_order.len(),
            "missing credited review on a published change"
        );
        rows.push(json!({
            "provider":provider, "eligible_at_setup":eligible,
            "granted":opening.capacity, "reserve_percent":opening.reserve_percent,
            "reserve":opening.reserve_floor(at, false),
            "routine":routine, "spent":final_ledger.spent,
            "remaining":final_ledger.available(at, false).units, "reviews":reviews
        }));
    }
    Ok(json!({
        "format":"kithrail/mixed-allowance/v1", "baseline":"before_dispatch",
        "eligibility":"after_fresh_reading", "outcomes":"after_publication",
        "included":rows
    }))
}

pub(super) fn verify(peers: &[Arc<Runtime>], project: &str) -> Result<()> {
    let owner = &peers[0];
    let reservation = hold(owner)?;
    let costs = owner.db.allowance(METERED)?;
    ensure!(
        costs.billed_micros == 0
            && costs.spent == 0
            && owner.db.account_usage(METERED)?.tokens.calls == 2,
        "delayed billing failed to stop the first planner"
    );
    // Both reviewers introduce themselves and vote three times. Only
    // the backup planner may take the subsequent direct request.
    for (rt, alias, calls) in [(&peers[1], SHARED, 5), (&peers[2], INCLUDED, 4)] {
        let ledger = rt.db.allowance(alias)?;
        ensure!(
            ledger.outstanding.is_empty()
                && ledger.spent == calls
                && ledger.billed_micros == 0
                && rt.db.account_usage(alias)?.tokens.calls == calls,
            "unexpected call totals for {alias}: {ledger:?}"
        );
    }
    let canonical = owner.db.view(project)?;
    let publications = &canonical.publication_order;
    ensure!(
        peers.len() == 3
            && publications
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == 3,
        "expected three distinct changes"
    );
    for rt in peers {
        let v = rt.db.view(project)?;
        let text = serde_json::to_string(&v)?;
        ensure!(
            v.agents.len() == 4
                && &v.publication_order == publications
                && [METERED, SHARED, INCLUDED]
                    .iter()
                    .all(|alias| !text.contains(alias)),
            "expected four identities, three changes and no private account information"
        );
        for id in &v.publication_order {
            let c = &v.candidates[id];
            let reviewers = c
                .reviews
                .keys()
                .map(|id| v.agents[id].provider.as_str())
                .collect::<std::collections::BTreeSet<_>>();
            ensure!(
                c.authors.len() == 1
                    && c.published
                    && c.reviews.len() == 2
                    && c.authors
                        .iter()
                        .chain(c.reviews.keys())
                        .map(|id| &v.agents[id].node)
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        == 3
                    && c.authors.iter().all(|id| v.agents[id].provider == "local")
                    && reviewers == ["codex", "cursor"].into(),
                "incorrect author or independent reviewer identities"
            );
        }
    }
    // Reconcile once, after all changes, using this fixture's final bill.
    owner.settle_account(
        METERED,
        &reservation,
        &Exposure {
            units: 2,
            micros: 180,
        },
    )?;
    let ready = exposure(&owner.db, &owner.settings().bindings["claude"], true)?;
    ensure!(
        ready
            == Exposure {
                units: 1,
                micros: 720
            },
        "settled calls were refunded or the old ceiling reused"
    );
    ensure!(
        owner
            .settle_account(
                METERED,
                &reservation,
                &Exposure {
                    units: 2,
                    micros: 180
                }
            )
            .is_err(),
        "duplicate final bill accepted"
    );
    let ledger = owner.db.allowance(METERED)?;
    ensure!(
        ledger.outstanding.is_empty() && ledger.spent == 2 && ledger.billed_micros == 180,
        "the reconciled amount changed"
    );
    let review_count = publications
        .iter()
        .map(|key| canonical.candidates[key].reviews.len())
        .sum::<usize>();
    let efficiency = allowance_yield(peers, &canonical)?;
    println!(
        "KITHRAIL_AUTONOMY {}",
        serde_json::json!({
            "peers":peers.len(),"agents":canonical.agents.len(),"changes":publications.len(),
            "independent_reviews":review_count,"duplicate_settlement_rejected":true,
            "scripted_providers":true,"credit_held_micros":costs.outstanding[&reservation].micros,
            "settled_micros":ledger.billed_micros,"next_bound_micros":ready.micros,
            "mock_calls":[ledger.spent,peers[1].db.allowance(SHARED)?.spent,peers[2].db.allowance(INCLUDED)?.spent]
        })
    );
    println!("KITHRAIL_ALLOWANCE_YIELD {efficiency}");
    println!(
        "one metered plan, local corrections, six independent reviews and an included replacement planner"
    );
    Ok(())
}
