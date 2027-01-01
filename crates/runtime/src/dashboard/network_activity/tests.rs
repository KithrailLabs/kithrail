use super::*;

fn id(value: u64) -> String {
    format!("0x{value:064x}")
}

pub(super) fn status() -> Status {
    Status {
        chain_id: (0x4b4954 << 24) + 1,
        chain: id(100),
        registry_root: id(200),
        height: 5,
        block_hash: id(5),
        timestamp: 7300,
        genesis_time: 100,
        heartbeat_seconds: 1,
        clock_rate: 1,
        first_retained: 1,
        quorum: true,
        consistency_error: None,
        highest_reported: Some(5),
        execution_version: json!(4),
        founder: Value::Null,
    }
}

fn fee() -> Value {
    json!({
        "status":"collecting", "basisPoints":100, "collecting":true,
        "activatedAt":200, "revision":2, "changedAt":6000, "lastVerifiedWorkAt":4200,
        "recipient":"omit", "evidence":"omit", "paidWei":"500", "private":"omit"
    })
}

#[test]
fn maintenance_summary_exposes_only_public_relay_fields() {
    let mut head = status();
    assert!(head.maintenance().is_null());
    head.founder = fee();
    for (state, collecting) in [
        ("collecting", true),
        ("challenged", true),
        ("notice", true),
        ("suspended", false),
    ] {
        head.founder["status"] = json!(state);
        head.founder["collecting"] = json!(collecting);
        assert_eq!(
            head.maintenance(),
            json!({
                "status": state, "collecting":collecting, "basis_points":100, "last_work":4200
            })
        );
    }
    head.founder = json!({"status":"nominated","collecting":false,"basisPoints":100,
        "activatedAt":0,"lastVerifiedWorkAt":0,"revision":0,"changedAt":0});
    head.execution_version = json!(3);
    assert_eq!(
        head.maintenance(),
        json!({"status":"nominated","collecting":false,
        "basis_points":100, "last_work":null})
    );
}

#[test]
fn malformed_maintenance_keeps_the_epoch_readable() -> Result<()> {
    let mut head = status();
    let hour = head.end()?;
    for (key, bad) in [
        ("status", json!("unexpected text")),
        ("collecting", json!(false)),
        ("basisPoints", json!(101)),
        ("revision", json!(0)),
        ("activatedAt", json!(90)),
        ("lastVerifiedWorkAt", json!(6100)),
        ("changedAt", json!(7301)),
        ("invalid", json!(true)),
    ] {
        head.founder = fee();
        head.founder[key] = bad;
        assert_eq!(head.maintenance(), json!({"status":"unavailable"}), "{key}");
        assert_eq!(head.end()?, hour);
    }
    head.founder = fee();
    head.execution_version = json!(3);
    assert_eq!(head.maintenance(), json!({"status":"unavailable"}));
    head.founder = json!({"invalid":true});
    assert_eq!(head.maintenance(), json!({"status":"unavailable"}));
    assert_eq!(head.end()?, hour);
    Ok(())
}

fn reply(n: u64, time: u64) -> Reply<Block> {
    Reply {
        id: n,
        jsonrpc: "2.0".into(),
        error: None,
        result: Block {
            number: format!("0x{n:x}"),
            hash: id(n),
            parent_hash: id(n - 1),
            timestamp: format!("0x{time:x}"),
            transactions: n as u32,
            kithrail: Details {
                finalized: true,
                proposer: id(20 + n % 2),
                farm_actions: 2,
                work: vec![],
            },
        },
    }
}

#[test]
fn last_settled_hour_follows_genesis_despite_empty_slots_and_wire_reordering() -> Result<()> {
    let head = status();
    let mut scan = Scan::new(&head, head.end()?);
    assert_eq!((scan.start, scan.end), (3700, 7300));
    assert_eq!(scan.next()?, Some(1));
    scan.page(
        1,
        vec![
            reply(4, 7299),
            reply(1, 3699),
            reply(5, 7300),
            reply(2, 3700),
            reply(3, 4300),
        ],
    )?;
    assert!(scan.next()?.is_none());
    assert_eq!(scan.totals.intervals, [2, 3, 0, 0, 0, 4]);
    assert_eq!(scan.totals.transactions, 9);
    assert_eq!(scan.totals.blocks, 3);
    assert_eq!(scan.totals.proposers, 2);
    assert_eq!(scan.totals.farm_actions, 6);
    Ok(())
}

#[test]
fn absent_history_and_misleading_replies_never_become_zero_counts() -> Result<()> {
    let mut head = status();
    head.first_retained = 5;
    let mut scan = Scan::new(&head, head.end()?);
    scan.page(5, vec![reply(5, 7300)])?;
    assert_eq!(scan.next().unwrap_err().to_string(), PRUNED);
    for variant in 0..12 {
        let mut scan = Scan::new(&head, head.end()?);
        let mut b = reply(5, 7300);
        match variant {
            0 => b.id = 4,
            1 => b.jsonrpc = "1.0".into(),
            2 => b.result.number = "0x3".into(),
            3 => b.result.timestamp = "0x1".into(),
            4 => b.result.hash = id(47),
            5 => b.result.kithrail.finalized = false,
            6 => b.result.parent_hash = id(5),
            7 => b.result.kithrail.proposer.clear(),
            8 => b.result.transactions = 65,
            9 => b.result.number = "0x05".into(),
            10 => b.error = Some(json!("failed")),
            _ => b.result.parent_hash = "bad".into(),
        }
        assert!(scan.page(5, vec![b]).is_err(), "variant {variant}");
    }
    let mut scan = Scan::new(&head, head.end()?);
    assert!(scan.page(5, vec![]).is_err());
    let mut scan = Scan::new(&head, head.end()?);
    assert!(scan.page(4, vec![reply(5, 7300), reply(5, 7300)]).is_err());
    let mut scan = Scan::new(&head, head.end()?);
    let mut b = reply(5, 7300);
    b.result.parent_hash = id(123);
    assert!(scan.page(4, vec![b, reply(4, 7299)]).is_err());
    Ok(())
}

#[test]
fn stopped_or_unrecognized_chains_and_invalid_clock_values_are_rejected() {
    for variant in 0..12 {
        let mut head = status();
        match variant {
            0 => head.quorum = false,
            1 => head.consistency_error = Some("disagreement".into()),
            2 => head.highest_reported = Some(6),
            3 => head.chain_id = 1,
            4 => head.timestamp = 0,
            5 => head.clock_rate = 0,
            6 => head.heartbeat_seconds = 0,
            7 => head.first_retained = 0,
            8 => head.height = u64::MAX,
            9 => {
                head.height = 0;
                head.highest_reported = None;
            }
            10 => head.registry_root.clear(),
            _ => head.timestamp = u64::MAX,
        }
        assert!(head.end().is_err(), "variant {variant}");
    }
}

#[test]
fn a_whole_hour_without_blocks_is_different_from_missing_data() -> Result<()> {
    let mut head = status();
    head.height = 2;
    head.block_hash = id(2);
    head.highest_reported = Some(2);
    let mut scan = Scan::new(&head, head.end()?);
    scan.page(1, vec![reply(2, 7300), reply(1, 150)])?;
    assert!(scan.next()?.is_none());
    assert_eq!(scan.totals.blocks, 0);
    assert_eq!(scan.totals.transactions, 0);
    Ok(())
}
