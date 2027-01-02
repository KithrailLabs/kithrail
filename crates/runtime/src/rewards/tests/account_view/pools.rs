use super::*;
use crate::rewards::pool_statement::{self, PoolStatement, Status, Ticket};

fn row(i: u8, status: Status, amount: Option<u128>) -> Ticket {
    Ticket {
        project: "70".repeat(32),
        ticket: format!("{i:02x}").repeat(32),
        status,
        credited_wei: amount.map(|x| x.to_string()),
    }
}

fn report(account: &Statement) -> PoolStatement {
    PoolStatement {
        version: 1,
        observer: account.observer.clone(),
        network: account.network.clone(),
        chain_id: account.chain_id,
        device: account.device.clone(),
        activation: account.activation.clone(),
        address: account.address.clone(),
        observed_at: account.observed_at,
        height: account.height,
        chain_time: account.chain_time,
        block: account.block.clone(),
        state_root: account.state_root.clone(),
        expires_at: account.observed_at + 18,
        tickets: vec![
            row(1, Status::Unclaimed, Some(18_000_000_000_000_000)),
            row(2, Status::Unclaimed, Some(16_000_000_000_000_000)),
            row(3, Status::Excluded, None),
        ],
    }
}

fn submit(rt: &Runtime, observer: &Identity, v: &PoolStatement) -> Result<Value> {
    let request = json!({
        "action":"import_pool_statement",
        "statement":observer.sign(pool_statement::DOMAIN, v.clone())
    });
    rt.rewards(serde_json::from_value(request)?)
}

fn advance(v: &mut PoolStatement, block: &str) {
    v.height += 1;
    v.block = block.repeat(32);
    v.state_root = digest(block);
    v.chain_time += 6;
}

#[test]
fn paid_ticket_selection_survives_restart_separately_from_network_rewards() -> Result<()> {
    let home = tempfile::tempdir()?;
    let id = Identity::generate();
    let observer = Identity::generate();
    let rt = runtime(&home, &id)?;
    pair_disposable(&rt)?;
    let active = rt.reward_session()?.unwrap().active.unwrap();
    let account = fixture(&active, &observer);
    let mut v = report(&account);
    assert!(submit(&rt, &observer, &v).is_err());
    let signed = observer.sign(statement::DOMAIN, account.clone());
    let prior = import(&rt, signed.clone(), Some(pin(&account)))?;
    let first = submit(&rt, &observer, &v)?;
    let display = &first["pool_statement"];
    assert_eq!(display["outstanding_wei"], "34000000000000000");
    assert_eq!(display["claimed_wei"], "0");
    assert_eq!(display["tickets"], 3);
    assert_eq!(display["excluded"], 1);
    assert_eq!(display["expires_at"], v.expires_at);
    assert_eq!(display["stale"], false);
    assert_eq!(first["statement"], prior["statement"]);
    assert_eq!(first["assignments"], 0);
    assert!(!first.to_string().contains(&v.tickets[0].ticket));
    assert!(!first.to_string().contains(&v.tickets[0].project));
    assert!(rt.farm_activation("test", "device", "test").is_err());
    assert!(submit(&rt, &observer, &v).is_err());
    drop(rt);
    let rt = runtime(&home, &id)?;
    assert_eq!(rt.reward_status()?, first);
    let old = v.clone();
    advance(&mut v, "51");
    v.tickets[1].status = Status::Claimed;
    let next = submit(&rt, &observer, &v)?;
    assert_eq!(
        next["pool_statement"]["outstanding_wei"],
        "18000000000000000"
    );
    assert_eq!(next["pool_statement"]["claimed_wei"], "16000000000000000");
    assert!(submit(&rt, &observer, &old).is_err());
    advance(&mut v, "52");
    v.tickets[0].status = Status::Claimed;
    let paid = submit(&rt, &observer, &v)?;
    assert_eq!(paid["pool_statement"]["outstanding_wei"], "0");
    assert_eq!(paid["pool_statement"]["claimed_wei"], "34000000000000000");
    assert_eq!(paid["statement"], prior["statement"]);
    let mut rollback = v.clone();
    advance(&mut rollback, "53");
    rollback.tickets[1].status = Status::Unclaimed;
    assert!(submit(&rt, &observer, &rollback).is_err());
    assert_eq!(rt.reward_status()?, paid);
    // A smaller export replaces the entire selection instead of accumulating it.
    v.tickets.truncate(1);
    let smaller = submit(&rt, &observer, &v)?;
    assert_eq!(smaller["pool_statement"]["tickets"], 1);
    assert_eq!(
        smaller["pool_statement"]["claimed_wei"],
        "18000000000000000"
    );
    let mut fresh = account.clone();
    fresh.height = v.height + 1;
    fresh.chain_time = v.chain_time + 6;
    fresh.block = "54".repeat(32);
    let later = import(&rt, observer.sign(statement::DOMAIN, fresh), None)?;
    assert_eq!(later["pool_statement"]["stale"], true);
    assert!(submit(&rt, &observer, &v).is_err());
    let cleared = rt.rewards(ForgetPoolStatement)?;
    assert_eq!(cleared["statement"], later["statement"]);
    assert!(cleared["pool_statement"].is_null());
    advance(&mut v, "55");
    advance(&mut v, "56");
    submit(&rt, &observer, &v)?;
    assert!(rt.rewards(ForgetStatement)?["pool_statement"].is_null());
    assert!(submit(&rt, &observer, &v).is_err());
    import(&rt, signed, Some(pin(&account)))?;
    submit(&rt, &observer, &v)?;
    assert!(rt.rewards(Revoke)?["pool_statement"].is_null());
    assert!(submit(&rt, &observer, &v).is_err());
    pair_disposable(&rt)?;
    let active = rt.reward_session()?.unwrap().active.unwrap();
    let rotated = fixture(&active, &observer);
    import(
        &rt,
        observer.sign(statement::DOMAIN, rotated.clone()),
        Some(pin(&rotated)),
    )?;
    assert!(submit(&rt, &observer, &v).is_err());
    submit(&rt, &observer, &report(&rotated))?;
    assert_eq!(rt.rewards(Disable)?, json!({"state":"disabled"}));
    Ok(())
}

#[test]
fn expired_observations_stay_historical_across_clock_rollback_and_restart() -> Result<()> {
    let home = tempfile::tempdir()?;
    let id = Identity::generate();
    let observer = Identity::generate();
    let rt = runtime(&home, &id)?;
    pair_disposable(&rt)?;
    let active = rt.reward_session()?.unwrap().active.unwrap();
    let mut account = fixture(&active, &observer);
    let mut tickets = report(&account);
    let observed = account.observed_at;
    let signed = observer.sign(statement::DOMAIN, account.clone());
    import(&rt, signed.clone(), Some(pin(&account)))?;
    submit(&rt, &observer, &tickets)?;
    let at = |time| rt.reward_status_at(None, || time);
    assert_eq!(at(observed + 17)?["pool_statement"]["stale"], false);
    assert_eq!(at(observed + 18)?["pool_statement"]["stale"], true);
    assert_eq!(at(observed)?["pool_statement"]["stale"], true);
    assert_eq!(at(observed + 600)?["statement"]["stale"], false);
    assert_eq!(at(observed + 601)?["statement"]["stale"], true);
    drop(rt);

    let rt = runtime(&home, &id)?;
    let status = rt.rewards(RewardRequest::Status)?;
    assert_eq!(status["statement"]["stale"], true);
    assert_eq!(status["pool_statement"]["stale"], true);
    assert!(import(&rt, signed, None).is_err());
    let mut session = rt.reward_session()?.unwrap();
    let active = session.active.as_mut().unwrap();
    // A new account observation cannot refresh the independent selection.
    let later = observed + 602;
    account.observed_at = later;
    statement::import(
        active,
        observer.sign(statement::DOMAIN, account),
        None,
        &id.id(),
        later,
    )?;
    assert_eq!(statement::view(active, &id.id(), later)?["stale"], false);
    assert!(active.pool_historical);
    advance(&mut tickets, "57");
    tickets.observed_at = later;
    tickets.expires_at = later + 18;
    pool_statement::import(
        active,
        observer.sign(pool_statement::DOMAIN, tickets),
        &id.id(),
        later,
    )?;
    assert_eq!(
        pool_statement::view(active, &id.id(), later)?.unwrap()["stale"],
        false
    );
    assert!(!active.pool_historical);
    Ok(())
}

#[test]
fn pool_reports_require_current_exact_scope_and_distinct_well_formed_credits() -> Result<()> {
    let home = tempfile::tempdir()?;
    let id = Identity::generate();
    let observer = Identity::generate();
    let rt = runtime(&home, &id)?;
    pair_disposable(&rt)?;
    let mut active = rt.reward_session()?.unwrap().active.unwrap();
    let account = fixture(&active, &observer);
    let at = account.observed_at;
    let device = &id.id();
    statement::import(
        &mut active,
        observer.sign(statement::DOMAIN, account.clone()),
        Some(pin(&account)),
        device,
        at,
    )?;
    let v = report(&account);
    let sign = |x| observer.sign(pool_statement::DOMAIN, x);
    let mut bad_sig = sign(v.clone());
    bad_sig.value.tickets[0].credited_wei = Some("1".into());
    assert!(pool_statement::import(&mut active, bad_sig, device, at).is_err());
    let wrong_domain = observer.sign(statement::DOMAIN, v.clone());
    assert!(pool_statement::import(&mut active, wrong_domain, device, at).is_err());
    let other = Identity::generate();
    let mut other_report = v.clone();
    other_report.observer = other.id();
    assert!(
        pool_statement::import(
            &mut active,
            other.sign(pool_statement::DOMAIN, other_report),
            device,
            at
        )
        .is_err()
    );
    assert!(pool_statement::import(&mut active, sign(v.clone()), device, at - 1).is_err());
    assert!(pool_statement::import(&mut active, sign(v.clone()), device, at + 18).is_err());
    for i in 0..26 {
        let mut bad = v.clone();
        match i {
            0 => bad.device = observer.id(),
            1 => bad.activation = "a1".repeat(32),
            2 => bad.address = wallet().1,
            3 => bad.chain_id += 1,
            4 => bad.network = "a2".repeat(32),
            5 => bad.block = "a3".repeat(32),
            6 => bad.state_root = "a4".repeat(32),
            7 => bad.height -= 1,
            8 => bad.chain_time += 1,
            9 => bad.tickets.clear(),
            10 => bad.tickets = (1..=33).map(|n| row(n, Status::Claimed, Some(1))).collect(),
            11 => bad.tickets.swap(0, 1),
            12 => bad.tickets.insert(1, bad.tickets[0].clone()),
            13 => bad.tickets[0].ticket = "00".repeat(32),
            14 => bad.tickets[0].project = "AA".repeat(32),
            15 => bad.tickets[0].credited_wei = None,
            16 => bad.tickets[0].credited_wei = Some("01".into()),
            17 => bad.tickets[0].credited_wei = Some("0".into()),
            18 => bad.tickets[0].credited_wei = Some("1.2".into()),
            19 => bad.tickets[0].credited_wei = Some(statement::MAX_WEI.to_string()),
            20 => bad.tickets[2].credited_wei = Some("2".into()),
            21 => bad.expires_at = at + 61,
            22 => bad.expires_at = at,
            23 => bad.version = 2,
            24 => bad.observed_at = at - 1,
            25 => bad.tickets[0].credited_wei = Some((statement::MAX_WEI + 1).to_string()),
            _ => unreachable!(),
        }
        assert!(
            pool_statement::import(&mut active, sign(bad), device, at).is_err(),
            "case {i}"
        );
        assert!(active.pool_statement.is_none());
    }
    let mut extra = serde_json::to_value(&v)?;
    extra["tickets"][0]["claim"] = json!(true);
    assert!(serde_json::from_value::<PoolStatement>(extra).is_err());
    let mut paid = v.clone();
    paid.tickets = (1..=32)
        .map(|n| row(n, Status::Claimed, Some(statement::MAX_WEI)))
        .collect();
    pool_statement::import(&mut active, sign(paid), device, at + 17)?;
    for (when, stale) in [
        (at - 1, true),
        (at, false),
        (at + 17, false),
        (at + 18, true),
    ] {
        let view = pool_statement::view(&active, device, when)?.unwrap();
        assert_eq!(view["stale"], stale);
        assert_eq!(view["claimed_wei"], (statement::MAX_WEI * 32).to_string());
    }
    Ok(())
}
