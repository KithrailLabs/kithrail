use super::*;
use crate::tests::{local, project};
use kithrail_identity::Identity;
use std::fs;

pub(super) fn policy() -> TrialPolicy {
    TrialPolicy {
        publishers: ["Qwen".into()].into(),
        max_file_mib: 128,
        budget_mib: 256,
        keep: 2,
        auto_connect: false,
        explore: false,
        share_reports: false,
        try_reports: false,
    }
}
pub(super) fn trial_node() -> Result<(tempfile::TempDir, Arc<Runtime>, String)> {
    let home = tempfile::tempdir()?;
    let db = Store::open(home.path().join("db"), Identity::generate())?;
    let p = db.create(project())?;
    let rt = Runtime::new(db, home.path().into(), None)?;
    let b = local(&p, &["plan", "classify", "assist"]);
    rt.configure(Settings {
        projects: [(p.clone(), Assignment::new(rt.db.view(&p)?.spec))].into(),
        bindings: [(b.id.clone(), b)].into(),
        ..Default::default()
    })?;
    Ok((home, rt, p))
}

fn enable(rt: &Runtime, p: &str) -> Result<()> {
    let view = rt.access(p)?;
    let expected = revision(&view, &rt.settings(), None);
    rt.set_trials(p, &expected, Some(policy()))?;
    Ok(())
}

#[tokio::test]
async fn explicit_approval_is_local_versioned_and_revocable() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    let initial = rt.settings();
    let report = rt.dashboard(Some(&p))?;
    assert_eq!(report["model_trials"]["policy"], Value::Null);
    assert!(grants(&rt.db)?.is_empty());
    let expected = report["model_trials"]["expected"].as_str().unwrap();
    let mut bad = policy();
    bad.publishers = ["https://invalid.test/a".into()].into();
    assert!(rt.set_trials(&p, expected, Some(bad)).is_err());
    enable(&rt, &p)?;
    assert_eq!(digest(&rt.settings()), digest(&initial));
    assert!(!rt.settings().contribution.enabled);
    assert!(rt.set_trials(&p, expected, Some(policy())).is_err());
    let status = rt.dashboard(Some(&p))?;
    assert_eq!(status["model_trials"]["blocked"], "Contributions paused");
    assert_eq!(status["model_trials"]["policy"]["auto_connect"], false);
    let old = status["model_trials"]["expected"].as_str().unwrap();
    rt.set_licenses(
        None,
        initial.license_revision(),
        ModelLicenses([ModelLicense::Mit].into()),
    )
    .await?;
    let current = rt.dashboard(Some(&p))?;
    assert_eq!(current["model_trials"]["stale"], true);
    assert!(rt.set_trials(&p, old, Some(policy())).is_err());
    assert!(
        rt.set_trials(
            &p,
            current["model_trials"]["expected"].as_str().unwrap(),
            Some(policy())
        )
        .is_err()
    );
    rt.set_trials(
        &p,
        current["model_trials"]["expected"].as_str().unwrap(),
        None,
    )?;
    assert!(grants(&rt.db)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn existing_consent_does_not_silently_expand_shared_fields() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    let v = rt.access(&p)?;
    let s = rt.settings();
    for sharing in [false, true] {
        let policy = TrialPolicy {
            share_reports: sharing,
            ..policy()
        };
        let old = Grant {
            policy: policy.clone(),
            scope: scope(&v, &s),
        };
        rt.db
            .set_local(GRANTS, &Map::from([(p.clone(), old.clone())]))?;
        let summary = rt.trial_report(&v, &s)?;
        assert_eq!(summary["stale"], sharing);
        assert!(
            rt.set_trials(
                &p,
                &digest(&(scope(&v, &s), Some(&old))),
                Some(policy.clone())
            )
            .is_err()
        );
        let updated = rt.set_trials(&p, summary["expected"].as_str().unwrap(), Some(policy))?;
        assert_eq!(updated["stale"], false);
    }
    Ok(())
}

#[tokio::test]
async fn detaching_a_local_model_removes_unattended_download_consent() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    enable(&rt, &p)?;
    rt.detach(&p, Some("local"))?;
    assert!(grants(&rt.db)?.is_empty());
    Ok(())
}

#[tokio::test]
async fn pause_activity_ac_and_emergency_stop_interrupt_comparisons() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    enable(&rt, &p)?;
    let mut s = rt.settings();
    s.contribution.enabled = true;
    s.contribution.idle_seconds = 0;
    s.contribution.allow_battery = true;
    rt.configure(s)?;
    let mut h = Health {
        total_mib: 8192,
        free_mib: 6000,
        idle_secs: Some(601),
        on_ac: Some(true),
        ..Default::default()
    };
    rt.state.lock().health = h.clone();
    let token = rt.state.lock().configuration.child_token();
    let progress = rt.reserve_trial(&p, &token)?;
    assert!(rt.state.lock().testing_hardware());
    h.idle_secs = Some(2);
    rt.pressure(h.clone());
    assert!(token.is_cancelled());
    drop(progress);
    h.idle_secs = Some(601);
    h.on_ac = Some(false);
    rt.pressure(h.clone());
    let token = rt.state.lock().configuration.child_token();
    assert!(rt.reserve_trial(&p, &token).is_err());
    assert!(!rt.state.lock().trial_active());
    h.on_ac = Some(true);
    rt.pressure(h);
    let _progress = rt.reserve_trial(&p, &token)?;
    rt.stop_local()?;
    assert!(token.is_cancelled());
    Ok(())
}

#[test]
fn reservation_survives_restarts_deduplicates_hashes_and_is_not_reset_by_edits() -> Result<()> {
    let (_home, rt, p) = trial_node()?;
    let mut h = History::default();
    let mut item = Proof {
        file: "test.gguf".into(),
        sha256: "a".repeat(64),
        bytes: 128 * MIB,
        chain: vec![hub::Terms {
            repository: "Qwen/Example".into(),
            revision: "b".repeat(40),
            file: "LICENSE".into(),
            license: ModelLicense::Apache2,
            sha256: "c".repeat(64),
            text: String::new(),
            bases: vec![],
        }],
    };
    h.reserve(&policy(), &item, Skill::Assist, 2)?;
    rt.db.set_local(&ledger(&p), &h)?;
    let mut h: History = rt.db.local(&ledger(&p))?.unwrap();
    assert!(h.reserve(&policy(), &item, Skill::Assist, 2).is_err());
    assert_eq!(h.reserved_bytes, 128 * MIB);
    item.sha256 = "b".repeat(64);
    item.bytes += 1;
    assert!(h.reserve(&policy(), &item, Skill::Assist, 2).is_err());
    item.bytes -= 1;
    h.reserve(&policy(), &item, Skill::Assist, 2)?;
    assert!(h.hold(&policy()).is_some());
    assert_eq!(
        h.available(&TrialPolicy {
            max_file_mib: 64,
            ..policy()
        }),
        0
    );
    Ok(())
}

#[test]
fn recovery_only_removes_the_recorded_incomplete_weight() -> Result<()> {
    let (home, rt, _) = trial_node()?;
    let cache = home.path().join("models");
    let staging = cache.join(".trial-test");
    fs::create_dir_all(&staging)?;
    let hash = "a".repeat(64);
    let name = format!("{hash}.gguf");
    fs::write(staging.join(&name), b"partial")?;
    fs::hard_link(staging.join(&name), cache.join(&name))?;
    fs::write(cache.join("someone-else.gguf"), b"original")?;
    rt.db.set_local(
        "model-trials/staging/v1",
        &json!({"directory":".trial-test","hash":hash}),
    )?;
    rt.recover_trial()?;
    assert!(!staging.exists());
    assert!(!cache.join(name).exists());
    assert_eq!(fs::read(cache.join("someone-else.gguf"))?, b"original");
    rt.recover_trial()?;
    Ok(())
}

#[test]
fn synthetic_trials_change_the_prior_without_fabricating_real_experience() -> Result<()> {
    let (_home, rt, _) = trial_node()?;
    let mut fit = Fit::default();
    let hash = "1".repeat(64);
    rt.db.set_local(
        &probes::key(&hash),
        &Scores::from([(
            Skill::Assist,
            Score {
                correct: 6,
                ..Default::default()
            },
        )]),
    )?;
    rt.apply_trial_scores(&hash, &mut fit)?;
    assert!(fit.assist.score > fit.implement.score);
    assert_eq!(fit.assist.observations, 0);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn signed_benchmarks_replicate_without_grants_terms_or_model_files() -> Result<()> {
    let (home, owner, p) = trial_node()?;
    let path = home.path().join("tester");
    fs::create_dir(&path)?;
    let db = Store::open(path.join("db"), Identity::generate())?;
    let reporter_id = db.identity().id();
    let invite = owner.db.invite(
        &p,
        kithrail_core::Grant {
            device: db.identity().device(),
            role: Role::Executor,
            trusted: true,
            expires: 0,
        },
        600,
    )?;
    db.join(&owner.db.identity().id(), &invite)?;
    let sink = Peer::loopback(owner.db.clone(), 0).await?;
    let source = Peer::loopback(db.clone(), 0).await?;
    let incoming = source.address(&p);
    source.pull(&sink.address(&p)).await?;
    let tester = Runtime::new(db, path, None)?;
    let b = local(&p, &["plan", "classify", "assist"]);
    let mut settings = Settings {
        projects: [(p.clone(), Assignment::new(tester.db.view(&p)?.spec))].into(),
        bindings: [(b.id.clone(), b)].into(),
        ..Default::default()
    };
    settings.contribution.enabled = true;
    tester.configure(settings)?;
    tester.state.lock().health = Health {
        total_mib: 8192,
        free_mib: 6000,
        idle_secs: Some(1200),
        on_ac: Some(true),
        ..Default::default()
    };
    let grant = TrialPolicy {
        share_reports: true,
        ..policy()
    };
    let v = tester.access(&p)?;
    let expected = revision(&v, &tester.settings(), None);
    tester.set_trials(&p, &expected, Some(grant.clone()))?;
    let signed_grant = grants(&tester.db)?[&p].clone();
    let proof = Proof {
        file: "Example-Q4.gguf".into(),
        bytes: 96 * MIB,
        sha256: "a".repeat(64),
        chain: vec![hub::Terms {
            repository: "Qwen/Example-GGUF".into(),
            revision: "b".repeat(40),
            file: "LICENSE".into(),
            license: ModelLicense::Apache2,
            sha256: "c".repeat(64),
            text: "Private local notice fixture".into(),
            bases: vec![],
        }],
    };
    let mut h = History::default();
    h.reserve(&grant, &proof, Skill::Plan, 3)?;
    h.recent[0].score = Some(Score {
        correct: 6,
        peak_mib: 456,
        millis: 722,
        ..Default::default()
    });
    let token = CancellationToken::new();
    let mut private = signed_grant.clone();
    private.policy.share_reports = false;
    tester.report_trial(&v, &private, &proof, &h.recent[0], &token)?;
    assert!(tester.reports(&tester.access(&p)?)?.is_empty());
    tester.report_trial(&v, &signed_grant, &proof, &h.recent[0], &token)?;
    for _ in 0..2 {
        sink.pull(&incoming).await?;
    }
    let d = owner.dashboard(Some(&p))?;
    let list = d["model_trials"]["reports"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["node"], reporter_id);
    assert_eq!(list[0]["pin"]["sha256"], proof.sha256);
    assert_eq!(list[0]["score"]["correct"], 6);
    assert!(!d.to_string().contains("Private local notice fixture"));
    assert!(grants(&owner.db)?.is_empty());
    assert!(
        owner
            .db
            .local::<Scores>(&probes::key(&proof.sha256))?
            .is_none()
    );
    assert!(!owner.home.join("models").join("Example-Q4.gguf").exists());
    // The report can only trigger an independent comparison. Even successful
    // peer results cannot raise the score of any model on this computer.
    assert!(owner.reports(&owner.access(&p)?)?[0].suitable(
        &owner.db.identity().id(),
        &TrialPolicy {
            try_reports: true,
            ..policy()
        },
        &ModelLicenses::default(),
        &BTreeSet::new(),
        128 * MIB
    ));
    owner.db.revoke(&p, &reporter_id)?;
    assert!(owner.reports(&owner.access(&p)?)?.is_empty());
    sink.close().await?;
    source.close().await?;
    Ok(())
}
