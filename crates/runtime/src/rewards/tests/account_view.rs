use super::*;
use crate::rewards::statement::{self, Attribution, Entitlement, Statement};
use RewardRequest::*;

mod pools;

fn fixture(active: &Activation, observer: &Identity) -> Statement {
    let c = &active.pairing.challenge;
    Statement {
        version: 1,
        observer: observer.id(),
        network: "41".repeat(32),
        chain_id: c.value.chain_id,
        device: c.value.device.clone(),
        activation: c.hash(),
        address: c.value.address.clone(),
        observed_at: active.at,
        height: 654,
        chain_time: active.at + 86_400,
        block: "42".repeat(32),
        state_root: "43".repeat(32),
        nonce: "2".into(),
        balance_wei: "1234567890987654321".into(),
        claimed_wei: "1000000000000000000".into(),
        credits: Some(Entitlement {
            earned_wei: "1000000000000000001".into(),
            agents: vec![Attribution {
                agent: "62".repeat(32),
                earned_wei: "400".into(),
                available_wei: "1".into(),
            }],
        }),
    }
}
fn pin(v: &Statement) -> String {
    digest(&("kithrail/account-observer/v1", &v.network, &v.observer))
}
fn import(rt: &Runtime, signed: SignedStatement, source: Option<String>) -> Result<Value> {
    rt.rewards(ImportStatement {
        statement: Box::new(signed),
        source,
    })
}

#[test]
fn source_is_pinned_separately_and_a_statement_never_authorizes_work() -> Result<()> {
    let home = tempfile::tempdir()?;
    let id = Identity::generate();
    let observer = Identity::generate();
    let rt = runtime(&home, &id)?;
    pair_disposable(&rt)?;
    let active = rt.reward_session()?.unwrap().active.unwrap();
    let v = fixture(&active, &observer);
    let signed = observer.sign(statement::DOMAIN, v.clone());
    let source = pin(&v);
    assert!(import(&rt, signed.clone(), None).is_err());
    assert!(import(&rt, signed.clone(), Some(observer.id())).is_err());
    let mut wrong = signed.clone();
    wrong.value.nonce = "3".into();
    assert!(import(&rt, wrong, Some(source.clone())).is_err());
    let valid = import(&rt, signed.clone(), Some(source.clone()))?;
    assert_eq!(valid["assignments"], 0);
    assert_eq!(valid["statement"]["source"], source);
    assert_eq!(valid["statement"]["available_wei"], "1");
    assert_eq!(valid["statement"]["balance_wei"], "1234567890987654321");
    assert_eq!(
        valid["statement"]["credits"]["agents"][0]["available_wei"],
        "1"
    );
    assert!(!valid.to_string().contains(&signed.signature));
    assert!(rt.farm_activation("test", "device", "test").is_err());
    drop(rt);
    let rt = runtime(&home, &id)?;
    assert_eq!(rt.reward_status()?, valid);
    assert_eq!(import(&rt, signed.clone(), None)?, valid);
    let other = Identity::generate();
    let changed = fixture(&active, &other);
    let rotated = other.sign(statement::DOMAIN, changed.clone());
    assert!(import(&rt, rotated.clone(), Some(pin(&changed))).is_err());
    assert!(import(&rt, rotated.clone(), None).is_err());
    let mut next = v.clone();
    next.height += 1;
    next.chain_time += 6;
    next.block = "68".repeat(32);
    next.state_root = "69".repeat(32);
    next.nonce = "3".into();
    next.balance_wei = "0".into();
    next.claimed_wei = "1000000000000000001".into();
    next.credits.as_mut().unwrap().agents[0].available_wei = "0".into();
    let paid = import(&rt, observer.sign(statement::DOMAIN, next.clone()), None)?;
    assert_eq!(paid["statement"]["available_wei"], "0");
    assert_eq!(paid["statement"]["balance_wei"], "0");
    assert!(import(&rt, signed.clone(), Some(source.clone())).is_err());
    next.credits = None;
    let hidden = import(&rt, observer.sign(statement::DOMAIN, next), None)?;
    assert!(hidden["statement"]["available_wei"].is_null());
    assert!(hidden["statement"]["credits"].is_null());
    let active = rt.reward_session()?.unwrap().active.unwrap();
    let stale = statement::view(&active, &id.id(), active.at + 601)?;
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["nonce"], "3");
    let cleared = rt.rewards(ForgetStatement)?;
    assert_eq!(cleared["state"], "paired");
    assert!(cleared["statement"].is_null());
    assert!(import(&rt, signed.clone(), None).is_err());
    import(&rt, rotated, Some(pin(&changed)))?;
    rt.rewards(Revoke)?;
    assert!(import(&rt, signed.clone(), Some(source.clone())).is_err());
    pair_disposable(&rt)?;
    assert!(import(&rt, signed, Some(source)).is_err());
    assert!(rt.reward_status()?["statement"].is_null());
    rt.rewards(Disable)?;
    assert_eq!(rt.reward_status()?, json!({"state":"disabled"}));
    Ok(())
}

#[test]
fn even_a_pinned_source_cannot_import_inconsistent_or_ambiguous_amounts() -> Result<()> {
    let home = tempfile::tempdir()?;
    let id = Identity::generate();
    let observer = Identity::generate();
    let rt = runtime(&home, &id)?;
    pair_disposable(&rt)?;
    let mut active = rt.reward_session()?.unwrap().active.unwrap();
    let v = fixture(&active, &observer);
    let at = v.observed_at;
    let sign = |s| observer.sign(statement::DOMAIN, s);
    assert!(
        statement::import(
            &mut active,
            sign(v.clone()),
            Some(pin(&v)),
            &id.id(),
            at + 601
        )
        .is_err()
    );
    assert!(
        statement::import(
            &mut active,
            sign(v.clone()),
            Some(pin(&v)),
            &id.id(),
            at - 1
        )
        .is_err()
    );
    statement::import(&mut active, sign(v.clone()), Some(pin(&v)), &id.id(), at)?;
    let mut unknown = serde_json::to_value(&v)?;
    unknown["secret"] = json!(true);
    assert!(serde_json::from_value::<Statement>(unknown).is_err());
    for i in 0..28 {
        let mut bad = v.clone();
        let c = bad.credits.as_mut().unwrap();
        match i {
            0 => bad.chain_id += 1,
            1 => bad.network = "af".repeat(32),
            2 => bad.observer = id.id(),
            3 => bad.activation = "af".repeat(32),
            4 => bad.address = wallet().1,
            5 => bad.device = observer.id(),
            6 => bad.observed_at += 1,
            7 => bad.block = "12".repeat(32),
            8 => bad.state_root = "12".repeat(32),
            9 => bad.claimed_wei = "0".into(),
            10 => bad.version = 2,
            11 => bad.height -= 1,
            12 => bad.chain_time += 1,
            13 => bad.nonce = "1".into(),
            14 => bad.balance_wei = "0".into(),
            15 => c.agents.push(c.agents[0].clone()),
            16 => c.agents[0].available_wei = "401".into(),
            17 => c.agents[0].available_wei = "2".into(),
            18 => c.agents[0].earned_wei = "399".into(),
            19 => c.earned_wei = "0".into(),
            20 => c.agents.clear(),
            21 => c.agents[0].agent = "00".repeat(32),
            22 => bad.nonce = "18446744073709551616".into(),
            23 => c.earned_wei = "42000000000000000000000001".into(),
            24 => c.agents[0].earned_wei = "1000000000000000002".into(),
            25 => bad.height += 1,
            26 => bad.balance_wei = "1e3".into(),
            _ => bad.balance_wei = "+3".into(),
        }
        assert!(
            statement::import(&mut active, sign(bad), None, &id.id(), at).is_err(),
            "alteration {i}"
        );
    }
    // Hide one or more workers without changing any public fact. The
    // undisclosed owner total cannot be treated as zero.
    let mut limited = v.clone();
    limited.credits = None;
    statement::import(&mut active, sign(limited), None, &id.id(), at)?;
    for invalid in [
        "",
        "00",
        "+1",
        "-1",
        "1.2",
        "1e9",
        "01",
        " 1",
        "42000000000000000000000001",
    ] {
        let mut next = v.clone();
        next.height += 1;
        next.chain_time += 1;
        next.block = "88".repeat(32);
        next.balance_wei = invalid.into();
        assert!(statement::import(&mut active, sign(next), None, &id.id(), at).is_err());
    }
    Ok(())
}
