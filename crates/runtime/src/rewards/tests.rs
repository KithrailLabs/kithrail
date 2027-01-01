use super::*;
use k256::{ecdsa::SigningKey, elliptic_curve::Generate};
use kithrail_identity::Identity;
use sha3::{Digest, Keccak256};

const CHAIN: u64 = 82778318700545;

mod account_view;
mod fleet;
mod objective;
pub(crate) use objective::{WalletFixture, enroll_reviewers};

fn wallet() -> (SigningKey, String) {
    let key = SigningKey::generate();
    let raw = key.verifying_key().to_sec1_point(false);
    let hash = Keccak256::digest(&raw.as_bytes()[1..]);
    (key, format!("0x{}", hex::encode(&hash[12..])))
}

fn approve(key: &SigningKey, challenge: Signed<Challenge>) -> Result<PairingResponse> {
    let (sig, v) = key.sign_prehash_recoverable(&challenge.value.signing_hash());
    let wallet_signature = format!("0x{}{:02x}", hex::encode(sig.to_bytes()), v.to_byte() + 27);
    Ok(PairingResponse {
        challenge,
        wallet_signature,
        contract_consent: None,
    })
}

fn request(rt: &Runtime, address: &str) -> Result<Signed<Challenge>> {
    Ok(serde_json::from_value(rt.rewards(
        RewardRequest::Challenge {
            chain_id: CHAIN,
            address: address.to_owned(),
        },
    )?)?)
}

fn accept(rt: &Runtime, proof: &PairingResponse) -> Result<Value> {
    rt.rewards(RewardRequest::Pair {
        response: Box::new(proof.clone()),
    })
}

pub(crate) fn pair_disposable(rt: &Runtime) -> Result<()> {
    let (wallet, address) = wallet();
    rt.rewards(RewardRequest::Enable)?;
    accept(rt, &approve(&wallet, request(rt, &address)?)?)?;
    Ok(())
}

fn runtime(home: &tempfile::TempDir, who: &Identity) -> Result<Arc<Runtime>> {
    Runtime::new(
        Store::open(home.path().join("db"), who.clone())?,
        home.path().to_path_buf(),
        None,
    )
}

#[test]
fn reward_grants_are_project_local_and_paid_pins_require_current_workers() -> Result<()> {
    use crate::farm::{Choice, Mode, Request};

    let home = tempfile::tempdir()?;
    let rt = runtime(&home, &Identity::generate())?;
    let spec = ProjectSpec::observe("Guide", "Document sorting.");
    let first = rt.db.create(spec.clone())?;
    let second = rt.db.create(spec.clone())?;
    let assignment = Assignment::new(spec);
    // A pin can precede sign-in and contribution. It grants no work itself.
    rt.configure(Settings {
        projects: Map::from([
            (first.clone(), assignment.clone()),
            (second.clone(), assignment),
        ]),
        ..Settings::default()
    })?;
    let binding = crate::tests::local(&first, &["draft", "review"]);
    let profile = prompts::connection_profile(&prompts::sample_profile("Testing").to_string())?;
    let worker = prompts::agent(&binding, &rt.db.identity().id(), profile)?;
    let agent = worker.id();
    for project in [&first, &second] {
        rt.db.append(
            project,
            Action::Profile {
                agent: worker.clone(),
            },
        )?;
    }
    let (key, address) = wallet();
    let pair = || accept(&rt, &approve(&key, request(&rt, &address)?)?);
    let register = |project: &str, worker: &str| {
        rt.rewards(RewardRequest::Registration {
            project: project.into(),
            agent: worker.into(),
        })
    };
    let summary = |project: &str| -> Result<Value> {
        Ok(rt.dashboard(Some(project))?["rewards"]["local_grants"].clone())
    };
    let scheduler = Identity::generate();
    let pin = |mode, approval| {
        rt.farm_request(Request::Pin {
            choice: Choice {
                project: first.clone(),
                signer: scheduler.id(),
                mode,
                hours: 1,
                watch: false,
            },
            approval,
        })
    };
    rt.rewards(RewardRequest::Disable)?;
    assert!(summary(&first)?.is_null());
    pin(Mode::Personal, None)?;
    pin(Mode::Volunteer, None)?;
    rt.rewards(RewardRequest::Enable)?;
    pair()?;
    register(&first, "device")?;
    register(&second, &agent)?;
    let status = rt.reward_status()?;
    assert_eq!(status["assignments"], 2);
    assert!(status.get("local_grants").is_none());
    let device_only = json!({"project":first,"device":true,"agents":[],"scheduler":false});
    assert_eq!(summary(&first)?, device_only);
    assert_eq!(
        summary(&second)?,
        json!({"project":second,"device":false,"agents":[agent],"scheduler":true})
    );
    for mode in [Mode::Reward, Mode::Funded] {
        assert!(pin(mode, None).is_err());
        register(&first, &agent)?;
        assert_eq!(
            summary(&first)?,
            json!({"project":first,"device":true,"agents":[agent],"scheduler":true})
        );
        let preview = pin(mode, None)?;
        rt.rewards(RewardRequest::Withdraw {
            project: first.clone(),
            agent: agent.clone(),
        })?;
        assert!(pin(mode, Some(preview["approval"].as_str().unwrap().into())).is_err());
        assert_eq!(summary(&first)?, device_only);
        assert_eq!(summary(&second)?["agents"], json!([agent]));
    }
    // A retirement can arrive before local grant cleanup runs.
    register(&first, &agent)?;
    rt.db.append(
        &first,
        Action::RetireAgent {
            agent: agent.clone(),
        },
    )?;
    assert_eq!(summary(&first)?, device_only);
    assert!(register(&first, &agent).is_err());
    assert!(pin(Mode::Reward, None).is_err());
    rt.rewards(RewardRequest::Revoke)?;
    assert!(summary(&second)?.is_null());
    assert_eq!(pair()?["assignments"], 0);
    for project in [&first, &second] {
        assert_eq!(
            summary(project)?,
            json!({"project":project,"device":false,"agents":[],"scheduler":false})
        );
    }
    Ok(())
}

#[test]
fn wrong_device_network_beneficiary_signature_and_expiry_are_rejected() -> Result<()> {
    let device = Identity::generate();
    let (key, address) = wallet();
    let (foreign, _) = wallet();
    let c = Challenge::create(&device, CHAIN, &address, 100)?;
    let verify = |r: &PairingResponse, t| r.verify(&c, &device.id(), t);
    let valid = approve(&key, c.clone())?;
    verify(&valid, 100)?;
    verify(&valid, 699)?;
    assert!(verify(&valid, 99).is_err());
    assert!(verify(&valid, 700).is_err());
    assert!(verify(&approve(&foreign, c.clone())?, 100).is_err());
    assert!(valid.verify(&c, &Identity::generate().id(), 100).is_err());
    for alter in 0..7 {
        let mut bad = valid.clone();
        match alter {
            0 => bad.challenge.value.chain_id += 1,
            1 => bad.challenge.value.address = wallet().1,
            2 => bad.challenge.value.expires_at += 1,
            3 => bad.challenge.value.nonce = "00".repeat(32),
            4 => bad.challenge.signature.clear(),
            5 => bad.wallet_signature.replace_range(130.., "25"),
            _ => bad.wallet_signature.push('a'),
        }
        assert!(verify(&bad, 101).is_err());
    }
    let mut value = serde_json::to_value(valid)?;
    value["extra"] = json!(true);
    assert!(serde_json::from_value::<PairingResponse>(value).is_err());
    Ok(())
}

#[test]
fn new_and_restored_profiles_are_wallet_free_and_replays_fail() -> Result<()> {
    let home = tempfile::tempdir()?;
    let identity = Identity::generate();
    let rt = runtime(&home, &identity)?;
    let (key, address) = wallet();
    assert_eq!(rt.reward_status()?["state"], "unanswered");
    assert!(request(&rt, &address).is_err());
    rt.rewards(RewardRequest::Disable)?;
    assert!(request(&rt, &address).is_err());
    drop(rt);
    let rt = runtime(&home, &identity)?;
    assert_eq!(rt.reward_status()?["state"], "disabled");
    rt.rewards(RewardRequest::Enable)?;
    assert_eq!(rt.reward_status()?["state"], "enabled");
    let original = approve(&key, request(&rt, &address)?)?;
    let valid = approve(&key, request(&rt, &address)?)?;
    assert!(accept(&rt, &original).is_err());
    let status = accept(&rt, &valid)?;
    assert_eq!(status["state"], "paired");
    assert_eq!(status["address"], address);
    assert_eq!(status["assignments"], 0);
    assert!(!status.to_string().contains(&valid.wallet_signature));
    assert!(accept(&rt, &valid).is_err());
    assert!(request(&rt, &address).is_err());
    let path = home.path().join("copy");
    rt.db.backup(&path)?;
    assert!(
        !std::fs::read(&path)?
            .windows(address.len())
            .any(|w| w == address.as_bytes())
    );
    let restored = Store::open_backup(&path, identity.clone())?;
    restored.prepare_restore()?;
    assert!(restored.local::<Session>(SESSION)?.is_none());
    drop(restored);
    drop(rt);
    let rt = runtime(&home, &identity)?;
    assert_eq!(rt.reward_status()?["state"], "paired");
    rt.rewards(RewardRequest::Revoke)?;
    assert!(accept(&rt, &valid).is_err());
    let next = approve(&key, request(&rt, &address)?)?;
    assert!(accept(&rt, &valid).is_err());
    rt.rewards(RewardRequest::Disable)?;
    assert!(accept(&rt, &next).is_err());
    assert_eq!(rt.reward_status()?["state"], "disabled");
    assert!(rt.db.projects()?.is_empty());
    assert!(!rt.settings().contribution.enabled);
    Ok(())
}

#[test]
fn a_contract_pair_requires_prior_local_trust_and_consent_for_this_device() -> Result<()> {
    let home = tempfile::tempdir()?;
    let identity = Identity::generate();
    let verifier = Identity::generate();
    let rt = runtime(&home, &identity)?;
    let (wrong, owner) = wallet();
    let profile = ContractProfile {
        network: "11".repeat(32),
        chain_id: CHAIN,
        address: owner.clone(),
        code_hash: "66".repeat(32),
        verifier: verifier.id(),
    };
    let pin = profile.pin()?;
    let proposed = |profile: ContractProfile| RewardRequest::ContractChallenge {
        profile: Box::new(profile),
        expected: pin.clone(),
    };
    assert!(rt.rewards(proposed(profile.clone())).is_err());
    rt.rewards(RewardRequest::Enable)?;
    for i in 0..5 {
        let mut foreign = profile.clone();
        match i {
            0 => foreign.network = "23".repeat(32),
            1 => foreign.code_hash = "45".repeat(32),
            2 => foreign.chain_id += 10,
            3 => foreign.verifier = Identity::generate().id(),
            _ => foreign.address = wallet().1,
        };
        assert!(rt.rewards(proposed(foreign)).is_err());
    }
    let c: Signed<Challenge> = serde_json::from_value(rt.rewards(proposed(profile))?)?;
    let eoa = approve(&wrong, c.clone())?;
    assert!(accept(&rt, &eoa).is_err());
    let proof = pairing::ContractConsent {
        challenge: c.hash(),
        observed_at: c.value.issued_at,
        height: 18,
        block: "43".repeat(32),
        state_root: "65".repeat(32),
        signature_commitment: "41".repeat(32),
    };
    let response = |signed: Signed<pairing::ContractConsent>| PairingResponse {
        challenge: c.clone(),
        wallet_signature: String::new(),
        contract_consent: Some(signed),
    };
    assert!(
        accept(
            &rt,
            &response(Identity::generate().sign(pairing::CONSENT, proof.clone()))
        )
        .is_err()
    );
    for i in 0..6 {
        let mut invalid = proof.clone();
        match i {
            0 => invalid.observed_at = c.value.issued_at - 1,
            1 => invalid.observed_at = c.value.expires_at,
            2 => invalid.height = 0,
            3 => invalid.challenge = "ff".repeat(32),
            4 => invalid.block = "00".repeat(32),
            _ => invalid.signature_commitment.clear(),
        }
        assert!(accept(&rt, &response(verifier.sign(pairing::CONSENT, invalid))).is_err());
    }
    let valid = response(verifier.sign(pairing::CONSENT, proof));
    let mut mixed = valid.clone();
    mixed.wallet_signature = eoa.wallet_signature;
    assert!(accept(&rt, &mixed).is_err());
    let status = accept(&rt, &valid)?;
    assert_eq!(status["address"], owner);
    assert_eq!(status["contract_wallet"], true);
    assert_eq!(status["assignments"], 0);
    assert!(!status.to_string().contains(&verifier.id()));
    drop(rt);
    let rt = runtime(&home, &identity)?;
    assert_eq!(rt.reward_status()?["contract_wallet"], true);
    assert!(accept(&rt, &valid).is_err());
    rt.rewards(RewardRequest::Revoke)?;
    assert!(accept(&rt, &valid).is_err());
    request(&rt, &owner)?;
    assert!(accept(&rt, &valid).is_err());
    Ok(())
}
