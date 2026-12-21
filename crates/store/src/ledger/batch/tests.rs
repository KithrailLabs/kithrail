use super::*;

fn grant(db: &Store, calls: u16) -> Result<BatchLimit> {
    let auth = serde_json::json!({"scope":id(),"calls":calls});
    db.configure_account(
        "test",
        Allowance {
            capacity: 5,
            cap_micros: 1200,
            ..Default::default()
        },
        &auth,
        &(),
    )?;
    Ok(BatchLimit {
        authorization: digest(&auth),
        calls,
        ceiling_micros: 900,
    })
}

fn reservation() -> Exposure {
    Exposure {
        units: 1,
        micros: 900,
    }
}

#[test]
fn statements_carry_the_entire_cap_and_survive_restarts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = Identity::generate();
    let open = || Store::open(dir.path().join("node"), key.clone());
    let db = open()?;
    let limit = grant(&db, 3)?;
    let start = |db: &Store, token: &str| {
        db.reserve_batch("test", token.into(), reservation(), false, &limit)
    };
    let first = start(&db, "one")?;
    assert_eq!(first.available(now(), false).units, 3);
    assert_eq!(first.available(now(), false).micros, 300);
    assert!(start(&db, "overlap").is_err());
    assert!(
        db.reserve(
            "test",
            "included".into(),
            Exposure {
                units: 1,
                micros: 0
            },
            true
        )
        .is_err()
    );
    assert_eq!(db.allowance("test")?, first);
    db.finish_batch_call("test", "one", true)?;
    assert!(db.finish_batch_call("test", "one", true).is_err());
    assert!(db.settle("test", "one", &Exposure::default()).is_err());
    assert!(grant(&db, 4).is_err());
    drop(db);
    let db = open()?;
    let second = start(&db, "two")?;
    assert_eq!(second.outstanding.len(), 1);
    assert_eq!(
        second.outstanding["two"],
        Exposure {
            units: 2,
            micros: 900
        }
    );
    assert!(db.settle("test", "one", &reservation()).is_err());
    assert!(db.finish_batch_call("test", "one", false).is_err());
    db.finish_batch_call("test", "two", true)?;
    let third = start(&db, "three")?;
    assert_eq!(
        third.outstanding["three"],
        Exposure {
            units: 3,
            micros: 900
        }
    );
    assert_eq!(third.billed_micros, 0);
    db.finish_batch_call("test", "three", true)?;
    assert!(start(&db, "four").is_err());
    assert!(
        db.settle(
            "test",
            "three",
            &Exposure {
                units: 3,
                micros: 901
            }
        )
        .is_err()
    );
    assert!(
        db.settle(
            "test",
            "three",
            &Exposure {
                units: 2,
                micros: 10
            }
        )
        .is_err()
    );
    let settled = db.settle(
        "test",
        "three",
        &Exposure {
            units: 3,
            micros: 240,
        },
    )?;
    assert!(settled.batch.is_none() && settled.outstanding.is_empty());
    assert_eq!((settled.spent, settled.billed_micros), (3, 240));
    assert!(start(&db, "stale").is_err());
    let next = db.reserve_batch(
        "test",
        "four".into(),
        Exposure {
            units: 1,
            micros: 660,
        },
        false,
        &limit,
    )?;
    assert_eq!(next.outstanding["four"].micros, 660);
    db.finish_batch_call("test", "four", true)?;
    let final_call = |urgent| {
        db.reserve_batch(
            "test",
            "five".into(),
            Exposure {
                units: 1,
                micros: 660,
            },
            urgent,
            &limit,
        )
    };
    assert!(final_call(false).is_err());
    final_call(true)?;
    db.finish_batch_call("test", "five", true)?;
    let exhausted = db.settle(
        "test",
        "five",
        &Exposure {
            units: 2,
            micros: 660,
        },
    )?;
    assert_eq!((exhausted.spent, exhausted.billed_micros), (5, 900));
    assert!(final_call(true).is_err());
    Ok(())
}

#[test]
fn a_missing_receipt_fails_closed_and_unsent_calls_preserve_prior_work() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let key = Identity::generate();
    let open = || Store::open(dir.path().join("node"), key.clone());
    let db = open()?;
    let limit = grant(&db, 4)?;
    let start = |db: &Store, token: &str| {
        db.reserve_batch("test", token.into(), reservation(), false, &limit)
    };
    start(&db, "no-key")?;
    assert!(
        db.finish_batch_call("test", "no-key", false)?
            .batch
            .is_none()
    );
    start(&db, "first")?;
    db.finish_batch_call("test", "first", true)?;
    start(&db, "preflight")?;
    let held = db.finish_batch_call("test", "preflight", false)?;
    assert_eq!(held.outstanding["preflight"], reservation());
    assert_eq!(held.batch.unwrap().completed, 1);
    let uncertain = start(&db, "timeout")?;
    drop(db);
    let db = open()?;
    assert!(start(&db, "after-restart").is_err());
    assert_eq!(db.allowance("test")?, uncertain);
    assert!(
        db.configure_allowance("test", Allowance::default())
            .is_err()
    );
    db.withdraw_account("test", &())?;
    assert!(start(&db, "withdrawn").is_err());
    assert_eq!(db.allowance("test")?, uncertain);
    assert!(db.settle("test", "timeout", &Exposure::default()).is_err());
    let ledger = db.settle(
        "test",
        "timeout",
        &Exposure {
            units: 1,
            micros: 70,
        },
    )?;
    assert_eq!(ledger.billed_micros, 70);
    assert!(ledger.outstanding.is_empty());
    assert!(
        db.reserve_batch(
            "test",
            "old".into(),
            Exposure {
                units: 1,
                micros: 830
            },
            true,
            &limit
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn racing_siblings_cannot_hold_the_same_money_twice() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = Store::open(root.path().join("node"), Identity::generate())?;
    let limit = grant(&db, 3)?;
    let mut invalid = limit.clone();
    invalid.authorization = digest("different");
    assert!(
        db.reserve_batch("test", id(), reservation(), false, &invalid)
            .is_err()
    );
    for completed in 0..3 {
        let gate = Arc::new(std::sync::Barrier::new(6));
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let db = db.clone();
                let limit = limit.clone();
                let gate = gate.clone();
                std::thread::spawn(move || {
                    gate.wait();
                    db.reserve_batch("test", id(), reservation(), false, &limit)
                        .is_ok()
                })
            })
            .collect();
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|ok| *ok)
                .count(),
            1
        );
        let ledger = db.allowance("test")?;
        let (key, bound) = ledger.outstanding.first_key_value().unwrap();
        assert_eq!(bound.units, completed + 1);
        assert_eq!(bound.micros, 900);
        db.finish_batch_call("test", key, true)?;
    }
    Ok(())
}
