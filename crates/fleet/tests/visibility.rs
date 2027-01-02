//! Disposable private identities. No sockets or services are used.
use k256::ecdsa::SigningKey;
use kithrail_fleet::{Agent, Device, Fleet, Kind, MAX_PACKET, Phase, authorize, preview};
use sha3::{Digest, Keccak256};

const START: u64 = 1_800_000_000;
const CHAIN: u64 = 0x4b49_5400_0042;

fn approval(request: &str, account: u8, chain: u64) -> String {
    let key = SigningKey::from_slice(&[account; 32]).unwrap();
    let pubkey = key.verifying_key().to_sec1_point(false);
    let address = Keccak256::digest(&pubkey.as_bytes()[1..]);
    // Same test-only transport key even across different accounts: a stolen
    // discovery key alone must not let a different wallet enroll its device.
    authorize(
        request,
        START,
        chain,
        address[12..].try_into().unwrap(),
        &[91; 32],
        |digest| {
            let (sig, id) = key.sign_prehash_recoverable(digest);
            Ok((sig.to_bytes().into(), id.is_y_odd()))
        },
    )
    .unwrap()
}

fn enroll(seed: u8, kind: Kind, account: u8, chain: u64) -> (Device, Fleet) {
    let d = Device::new(&[seed; 32]).unwrap();
    let mut f = Fleet::default();
    let req = f.prepare(&d, kind, START).unwrap();
    let response = approval(&req, account, chain);
    f.enable(&d, kind, &response, START, None).unwrap();
    (d, f)
}

fn rows(count: u32) -> Vec<Agent> {
    (1..=count)
        .map(|n| Agent {
            id: format!("{n:064x}"),
            name: format!("Test Agent {n}"),
            state: match n % 4 {
                0 => Phase::Claimed,
                1 => Phase::Reviewing,
                2 => Phase::Working,
                _ => Phase::Paused,
            },
            project: Some("Project aaaaaaaa".into()),
            updated_at: Some(START),
            done: Some(3),
            total: Some(7),
        })
        .collect()
}

#[test]
fn expired_status_needs_a_new_addressed_report_after_reopen_and_clock_rollback() {
    let (viewer, mut roster) = enroll(1, Kind::Phone, 55, CHAIN);
    let (pc, mut source) = enroll(2, Kind::Computer, 55, CHAIN);
    let hello = roster.publish(&viewer, Kind::Phone, START, vec![]).unwrap();
    source.receive(&pc, Kind::Computer, START, &hello).unwrap();
    let report = source
        .publish(&pc, Kind::Computer, START + 1, rows(3))
        .unwrap();
    roster
        .receive(&viewer, Kind::Phone, START + 1, &report)
        .unwrap();
    assert!(!roster.retire_expired(START + 120));
    assert_eq!(
        roster
            .view(&viewer, Kind::Phone, START + 120, vec![])
            .unwrap()
            .nodes[1]
            .agents,
        rows(3)
    );
    assert!(roster.retire_expired(START + 121));
    assert!(!roster.retire_expired(START + 122));
    let saved = serde_json::to_vec(&roster).unwrap();
    assert!(
        !std::str::from_utf8(&saved)
            .unwrap()
            .contains("Project aaaaaaaa")
    );
    let mut restored: Fleet = serde_json::from_slice(&saved).unwrap();
    assert!(
        restored
            .receive(&viewer, Kind::Phone, START + 110, &report)
            .is_err()
    );
    let stale = restored
        .view(&viewer, Kind::Phone, START + 110, vec![])
        .unwrap();
    assert!(stale.enabled);
    let expired = &stale.nodes[1];
    assert_eq!(expired.expires_at, expired.at);
    assert_eq!(expired.agents[1].id, rows(3)[1].id);
    assert!(expired.agents.iter().all(|a| a.state == Phase::Unknown
        && a.project.is_none()
        && a.updated_at.is_none()
        && a.done.is_none()
        && a.total.is_none()));
    // A new discovery from a machine that lost its recipients has no
    // activity payload. Only a subsequent targeted report can show work.
    let next = source
        .publish(&pc, Kind::Computer, START + 122, rows(3))
        .unwrap();
    restored
        .receive(&viewer, Kind::Phone, START + 122, &next)
        .unwrap();
    let after = restored
        .view(&viewer, Kind::Phone, START + 122, vec![])
        .unwrap();
    assert_eq!(&after.nodes[1], expired);
    let hello = restored
        .publish(&viewer, Kind::Phone, START + 123, vec![])
        .unwrap();
    source
        .receive(&pc, Kind::Computer, START + 123, &hello)
        .unwrap();
    let new_report = source
        .publish(&pc, Kind::Computer, START + 124, rows(2))
        .unwrap();
    restored
        .receive(&viewer, Kind::Phone, START + 124, &new_report)
        .unwrap();
    assert_eq!(
        restored
            .view(&viewer, Kind::Phone, START + 124, vec![])
            .unwrap()
            .nodes[1]
            .agents,
        rows(2)
    );
}

#[test]
fn crossed_request_and_approval_deadlines_do_not_reopen_after_clock_rollback() {
    let (device, mut roster) = enroll(1, Kind::Phone, 55, CHAIN);
    let end = START + 30 * 86_400;
    assert!(!roster.retire_expired(end - 1));
    assert!(roster.retire_expired(end));
    assert!(!roster.enabled(&device, Kind::Phone, end - 1));
    assert!(
        roster
            .publish(&device, Kind::Phone, end - 1, vec![])
            .is_err()
    );
    let request = roster.prepare(&device, Kind::Phone, START).unwrap();
    let receipt = approval(&request, 55, CHAIN);
    assert!(!roster.retire_expired(START + 299));
    assert!(roster.retire_expired(START + 300));
    assert!(
        roster
            .enable(&device, Kind::Phone, &receipt, START + 299, None)
            .is_err()
    );
    assert!(
        roster
            .view(&device, Kind::Phone, START + 299, vec![])
            .unwrap()
            .pending
            .is_none()
    );
}

#[test]
fn three_computers_thirty_agents_then_a_restart_and_a_lost_connection() {
    let (d, mut f) = enroll(1, Kind::Phone, 55, CHAIN);
    let hello = f.publish(&d, Kind::Phone, START, vec![]).unwrap();
    let mut pcs = Vec::new();
    for i in 0..3 {
        let (source, mut member) = enroll(3 + i, Kind::Computer, 55, CHAIN);
        member
            .receive(&source, Kind::Computer, START, &hello)
            .unwrap();
        let packet = member
            .publish(&source, Kind::Computer, START + 1, rows(10))
            .unwrap();
        assert!(!packet.contains("Agent"));
        f.receive(&d, Kind::Phone, START + 1, &packet).unwrap();
        assert!(f.receive(&d, Kind::Phone, START + 1, &packet).is_err());
        pcs.push((source, member, packet));
    }
    let protected_local_input = serde_json::to_vec(&f).unwrap();
    let mut saved: Fleet = serde_json::from_slice(&protected_local_input).unwrap();
    let v = saved.view(&d, Kind::Phone, START + 1, vec![]).unwrap();
    assert_eq!(v.nodes.len(), 4);
    let all = v
        .nodes
        .iter()
        .flat_map(|n| n.agents.iter())
        .collect::<Vec<_>>();
    assert_eq!(all.len(), 30);
    assert_eq!(all.iter().filter(|a| a.state == Phase::Claimed).count(), 6);
    assert!(!serde_json::to_string(&v).unwrap().contains("signature"));
    for (source, member, old) in pcs.iter().take(2) {
        let packet = member
            .publish(source, Kind::Computer, START + 90, rows(10))
            .unwrap();
        saved.receive(&d, Kind::Phone, START + 95, &packet).unwrap();
        assert!(saved.receive(&d, Kind::Phone, START + 96, old).is_err());
    }
    assert!(saved.retire_expired(START + 121));
    let late = saved.view(&d, Kind::Phone, START + 121, vec![]).unwrap();
    let agents = late.nodes.iter().flat_map(|n| n.agents.iter());
    assert_eq!(
        agents.clone().filter(|a| a.state != Phase::Unknown).count(),
        20
    );
    assert_eq!(
        agents
            .filter(|a| a.state == Phase::Unknown
                && a.project.is_none()
                && a.done.is_none()
                && a.updated_at.is_none())
            .count(),
        10
    );
    let end = saved
        .view(&d, Kind::Phone, START + 86400 * 30, vec![])
        .unwrap();
    assert!(!end.enabled && end.nodes.is_empty());
}

#[test]
fn address_alone_or_an_unrelated_approval_cannot_join() {
    let d = Device::new(&[12; 32]).unwrap();
    let other = Device::new(&[13; 32]).unwrap();
    let mut f = Fleet::default();
    let req = f.prepare(&d, Kind::Phone, START).unwrap();
    let challenge = preview(&req, START).unwrap();
    assert_eq!(challenge.device, d.id());
    assert_eq!(challenge.expires_at, START + 300);
    for (field, changed) in [
        ("recipient", "ab".repeat(32)),
        ("kind", "computer".into()),
        ("nonce", "ef".repeat(32)),
    ] {
        let mut altered: serde_json::Value = serde_json::from_str(&req).unwrap();
        altered[field] = serde_json::json!(changed);
        assert!(preview(&altered.to_string(), START).is_err());
    }
    let receipt = approval(&req, 22, CHAIN);
    assert!(preview(&req, START + 300).is_err());
    assert!(
        f.enable(&other, Kind::Phone, &receipt, START, None)
            .is_err()
    );
    assert!(
        f.enable(
            &d,
            Kind::Phone,
            "0x0000000000000000000000000000000000000001",
            START,
            None
        )
        .is_err()
    );
    assert!(
        f.enable(
            &d,
            Kind::Phone,
            &receipt,
            START,
            Some((CHAIN, "0x0000000000000000000000000000000000000001"))
        )
        .is_err()
    );
    assert!(
        f.enable(&d, Kind::Phone, &receipt, START + 300, None)
            .is_err()
    );
    let mut altered: serde_json::Value = serde_json::from_str(&receipt).unwrap();
    altered["permit"]["expires_at"] = serde_json::json!(challenge.access_until + 1);
    assert!(
        f.enable(&d, Kind::Phone, &altered.to_string(), START, None)
            .is_err()
    );
    f.enable(&d, Kind::Phone, &receipt, START, None).unwrap();
    assert!(f.enable(&d, Kind::Phone, &receipt, START, None).is_err());
    assert!(!f.enabled(&other, Kind::Phone, START));
    assert!(!f.enabled(&d, Kind::Computer, START));
    f.disable();
    let new = f.prepare(&d, Kind::Phone, START + 4).unwrap();
    assert_ne!(new, req);
    assert!(
        f.enable(&d, Kind::Phone, &receipt, START + 4, None)
            .is_err()
    );
}

#[test]
fn no_activity_until_authorized_discovery_and_no_new_activity_after_block() {
    let (reader, mut phone) = enroll(1, Kind::Phone, 22, CHAIN);
    let (sender, mut second) = enroll(2, Kind::Phone, 22, CHAIN);
    let mut orphan = rows(1);
    orphan[0].state = Phase::Unknown;
    assert!(second.view(&sender, Kind::Phone, START, orphan).is_err());
    for (account, chain) in [(23, CHAIN), (22, CHAIN + 1)] {
        let (foreign, wrong) = enroll(4, Kind::Phone, account, chain);
        let untrusted = wrong
            .publish(&foreign, Kind::Phone, START, rows(2))
            .unwrap();
        assert!(
            phone
                .receive(&reader, Kind::Phone, START, &untrusted)
                .is_err()
        );
    }
    let wire = second
        .publish(&sender, Kind::Phone, START, rows(2))
        .unwrap();
    phone.receive(&reader, Kind::Phone, START, &wire).unwrap();
    assert_eq!(
        phone
            .view(&reader, Kind::Phone, START, vec![])
            .unwrap()
            .nodes
            .len(),
        1
    );
    let reply = phone
        .publish(&reader, Kind::Phone, START + 2, rows(2))
        .unwrap();
    assert!(
        second
            .receive(&sender, Kind::Phone, START + 1, &reply)
            .is_err()
    );
    assert!(
        second
            .receive(&sender, Kind::Phone, START + 122, &reply)
            .is_err()
    );
    let mut corrupted = reply.clone();
    corrupted.replace_range(
        0..3,
        if reply.starts_with("AAA") {
            "BBB"
        } else {
            "AAA"
        },
    );
    assert!(
        second
            .receive(&sender, Kind::Phone, START + 2, &corrupted)
            .is_err()
    );
    second
        .receive(&sender, Kind::Phone, START + 2, &reply)
        .unwrap();
    let v = second
        .view(&sender, Kind::Phone, START + 3, rows(1))
        .unwrap();
    assert_eq!(v.nodes[1].agents, rows(2));
    phone
        .block(&reader, Kind::Phone, START + 4, &sender.id())
        .unwrap();
    let blocked = phone
        .publish(&reader, Kind::Phone, START + 5, rows(4))
        .unwrap();
    second
        .receive(&sender, Kind::Phone, START + 5, &blocked)
        .unwrap();
    let old = second
        .view(&sender, Kind::Phone, START + 6, rows(1))
        .unwrap();
    assert_eq!(old.nodes[1].at, START + 2);
    let retry = second
        .publish(&sender, Kind::Phone, START + 7, vec![])
        .unwrap();
    assert!(
        phone
            .receive(&reader, Kind::Phone, START + 7, &retry)
            .is_err()
    );
}

#[test]
fn never_send_unbounded_or_unreviewed_fields() {
    let (d, mut f) = enroll(42, Kind::Computer, 22, CHAIN);
    assert!(
        f.receive(&d, Kind::Computer, START, &"a".repeat(MAX_PACKET + 1))
            .is_err()
    );
    let mut bad = rows(1);
    bad[0].project = Some("/private/source".into());
    assert!(f.publish(&d, Kind::Computer, START, bad).is_err());
    let mut bad = rows(2);
    bad[0].name = "Name\u{202e} trick".into();
    assert!(f.publish(&d, Kind::Computer, START, bad).is_err());
    let mut bad = rows(2);
    bad[0].done = Some(8);
    assert!(f.publish(&d, Kind::Computer, START, bad).is_err());
    let mut bad = rows(2);
    bad[0].id = bad[1].id.clone();
    assert!(f.publish(&d, Kind::Computer, START, bad).is_err());
    assert!(f.publish(&d, Kind::Computer, START, rows(129)).is_err());
    for i in 1..=31 {
        let (client, peer) = enroll(i, Kind::Phone, 22, CHAIN);
        let packet = peer.publish(&client, Kind::Phone, START, vec![]).unwrap();
        f.receive(&d, Kind::Computer, START, &packet).unwrap();
    }
    let mut full = rows(128);
    for a in &mut full {
        a.name = "a".repeat(96);
        a.done = Some(u32::MAX);
        a.total = a.done
    }
    assert!(
        f.publish(&d, Kind::Computer, START + 1, full)
            .unwrap()
            .len()
            <= MAX_PACKET
    );
}
