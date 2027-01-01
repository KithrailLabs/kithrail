use super::*;
use kithrail_identity::Identity;

fn goal(index: usize, revision: u32) -> Action {
    Action::Objective {
        id: format!("station{index}"),
        revision,
        title: format!("Check station {index}\n\nuntrusted body text"),
        priority: if index == 1 {
            Priority::Critical
        } else {
            Priority::Directed
        },
    }
}

#[test]
fn catch_up_is_scoped_bounded_and_durable_without_altering_signed_history() -> Result<()> {
    let root = tempfile::tempdir()?;
    let id = Identity::generate();
    let open = || {
        Runtime::new(
            Store::open(root.path().join("db"), id.clone())?,
            root.path().into(),
            None,
        )
    };
    let rt = open()?;
    let a = rt.db.create(crate::tests::project())?;
    let b = rt.db.create(crate::tests::project())?;
    for n in 1..=PAGE {
        rt.event(&a, goal(n, 1))?;
    }
    rt.event(&b, goal(PAGE + 1, 1))?;
    let first = rt.recap(None, false, None, None)?;
    assert_eq!(first["total"], PAGE + 1);
    assert_eq!(first["changed"], PAGE + 1);
    assert_eq!(first["items"].as_array().unwrap().len(), PAGE);
    assert_eq!(first["items"][0]["objective"], "station1");
    assert!(!first.to_string().contains("untrusted"));
    let last = rt.recap(None, false, first["next"].as_str(), None)?;
    assert_eq!(last["items"].as_array().unwrap().len(), 1);
    assert!(
        rt.recap(Some(&b), false, None, first["revision"].as_str())
            .is_err()
    );
    assert!(
        rt.recap(None, true, None, first["revision"].as_str())
            .is_err()
    );
    assert!(rt.recap(None, false, Some("2.invalid"), None).is_err());
    rt.event(&a, goal(1, 2))?;
    assert!(rt.recap(None, false, first["next"].as_str(), None).is_err());
    assert!(
        rt.recap(None, false, None, first["revision"].as_str())
            .is_err()
    );
    let prior = rt.db.record_ids(&a)?;
    let fresh = rt.recap(None, false, None, None)?;
    let changed = rt.recap(None, false, None, fresh["revision"].as_str())?;
    assert_eq!(changed["marked"], PAGE);
    assert!(
        rt.recap(None, false, None, fresh["revision"].as_str())
            .is_err()
    );
    assert_eq!(rt.db.record_ids(&a)?, prior);
    drop(rt);
    let rt = open()?;
    let one = rt.recap(None, false, None, None)?;
    assert_eq!(one["changed"], 1);
    rt.recap(None, false, None, one["revision"].as_str())?;
    assert_eq!(rt.recap(None, false, None, None)?["changed"], 0);
    rt.event(&a, goal(1, 3))?;
    let updates = rt.recap(Some(&a), false, None, None)?;
    assert_eq!(updates["changed"], 1);
    assert_eq!(updates["items"][0]["revision"], 3);
    assert_eq!(rt.recap(Some(&b), false, None, None)?["changed"], 0);
    Ok(())
}

#[test]
fn a_parallel_task_cannot_hide_a_question_or_acknowledge_work_on_another_device() -> Result<()> {
    let root = tempfile::tempdir()?;
    let owner = Store::open(root.path().join("owner"), Identity::generate())?;
    let peer = Store::open(root.path().join("observer"), Identity::generate())?;
    let project = owner.create(crate::tests::project())?;
    let grant = Grant {
        device: peer.identity().device(),
        role: Role::Contributor,
        trusted: false,
        expires: 0,
    };
    peer.join(&owner.identity().id(), &owner.invite(&project, grant, 600)?)?;
    owner.append(&project, goal(2, 1))?;
    owner.append(
        &project,
        Action::Plan {
            objective: "station2".into(),
            revision: 1,
            tasks: (1..=2)
                .map(|n| Work {
                    key: format!("map{n}"),
                    title: format!("Check platform {n}"),
                    domain: "code".into(),
                    depends: vec![],
                    criteria: vec!["Preserve existing timetables".into()],
                    risk: Risk::Routine,
                    needs: Needs::default(),
                })
                .collect(),
        },
    )?;
    let task = owner.view(&project)?.tasks.keys().next().unwrap().clone();
    let question = "Private schedule question";
    owner.append(
        &project,
        Action::Question {
            task: task.clone(),
            round: 0,
            text: question.into(),
        },
    )?;
    let sync = || {
        peer.ingest(
            &project,
            &owner.records(&project, &owner.record_ids(&project)?)?,
        )
    };
    sync()?;
    let rt = Runtime::new(peer.clone(), root.path().into(), None)?;
    let report = rt.recap(None, false, None, None)?;
    assert_eq!(report["attention"], 1);
    assert_eq!(report["items"][0]["phase"], "guidance");
    assert_eq!(report["items"][0]["task"], task);
    assert!(!report.to_string().contains(question));
    rt.recap(None, false, None, report["revision"].as_str())?;
    let reader = Runtime::new(owner.clone(), root.path().into(), None)?;
    assert_eq!(reader.recap(None, false, None, None)?["changed"], 1);
    assert_eq!(rt.recap(None, false, None, None)?["attention"], 1);
    owner.append(
        &project,
        Action::Answer {
            task: task.clone(),
            round: 0,
            question: question.into(),
            text: "Prefer the platform order already in use".into(),
        },
    )?;
    sync()?;
    let resolved = rt.recap(None, false, None, None)?;
    assert_eq!(resolved["attention"], 0);
    assert_eq!(resolved["items"][0]["counts"]["reopened"], 1);
    owner.revoke(&project, &peer.identity().id())?;
    peer.update(&project, &owner.charter(&project)?)?;
    assert_eq!(rt.recap(None, false, None, None)?["projects"], 0);
    assert!(rt.recap(Some(&project), false, None, None).is_err());
    assert!(
        rt.recap(None, false, None, resolved["revision"].as_str())
            .is_err()
    );
    Ok(())
}
