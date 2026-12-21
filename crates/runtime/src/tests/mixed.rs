//! The same screened issue, correction, suggestion and direct request as the
//! publication trial. Only the provider replies, statements and forge are fake.
use super::*;
use kithrail_providers::CodexStatus;
use kithrail_store::{Allowance, Exposure};

const METERED: &str = "fixture-metered";
const SHARED: &str = "fixture-window";
const INCLUDED: &str = "fixture-included";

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
    for rt in peers {
        let v = rt.db.view(project)?;
        let text = serde_json::to_string(&v)?;
        ensure!(
            v.agents.len() == 4
                && v.publication_order.len() == 3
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
    println!(
        "one metered plan, local corrections, six independent reviews and an included replacement planner"
    );
    Ok(())
}
