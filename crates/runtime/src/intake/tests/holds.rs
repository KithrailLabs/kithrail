use super::*;
use crate::farm::Mode;

fn held(mode: Mode) -> IntakeRequest {
    IntakeRequest {
        issue_hold: Some(mode),
        ..options()
    }
}

#[tokio::test]
async fn issue_terms_are_bound_to_the_exact_source_and_publisher_assignment() -> Result<()> {
    let (_dir, rt, p) = fixture()?;
    let api = Fake::default();
    let mut no_feed = held(Mode::Funded);
    no_feed.repository = None;
    for invalid in [no_feed, held(Mode::Personal), held(Mode::Volunteer)] {
        assert!(rt.configure_source(&p, invalid, None, &api).await.is_err());
    }
    assert_eq!(api.requests.load(Ordering::Relaxed), 0);
    let inspect = rt
        .configure_source(&p, held(Mode::Reward), None, &api)
        .await?;
    assert_eq!(inspect["issue_hold"], "reward");
    assert_eq!(inspect["device"], rt.db.identity().id());
    let approval = || Some(inspect["approval"].as_str().unwrap().to_owned());
    let mut changed = held(Mode::Reward);
    changed.follow_ups = false;
    for other in [options(), held(Mode::Funded), changed] {
        assert!(
            rt.configure_source(&p, other, approval(), &api)
                .await
                .is_err()
        );
    }
    rt.state
        .lock()
        .settings
        .projects
        .get_mut(&p)
        .unwrap()
        .validation = true;
    assert!(
        rt.configure_source(&p, held(Mode::Reward), approval(), &api)
            .await
            .is_err()
    );
    assert!(rt.access(&p)?.intake.is_none());
    assert!(rt.db.local::<Cursor>(&key(&p))?.is_none());
    Ok(())
}

#[tokio::test]
async fn each_new_issue_waits_across_restart_but_intake_changes_never_reprice_work() -> Result<()> {
    for mode in [Mode::Funded, Mode::Reward] {
        let (_dir, rt, p) = fixture()?;
        let mut api = Fake::default();
        enable(&rt, &p, &api).await?;
        rt.check_source(&p, true, &api).await?;
        let original = rt.access(&p)?.origins.keys().next().unwrap().clone();
        let grant = enable_terms(&rt, &p, &api, Some(mode)).await?;
        let cursor = rt.db.local::<Cursor>(&key(&p))?.unwrap();
        // A reader which ignores issue_hold checks only this direct equality.
        assert_ne!(cursor.grant, grant);
        assert!(cursor.authorizes(&grant));
        let mut old = serde_json::to_value(&cursor)?;
        old.as_object_mut().unwrap().remove("issue_hold");
        assert!(!serde_json::from_value::<Cursor>(old)?.authorizes(&grant));
        api.reports = json!([report(1), report(2)]);
        let fresh = Runtime::new(rt.db.clone(), rt.home.clone(), None)?;
        fresh.state.lock().settings = rt.settings();
        fresh.check_source(&p, true, &api).await?;
        fresh.check_source(&p, true, &api).await?;
        let v = fresh.access(&p)?;
        assert_eq!(v.origins.len(), 2);
        let new = v.origins.keys().find(|o| *o != &original).unwrap();
        let status = fresh.farm_request(FarmRequest::Status)?;
        assert_eq!(status["holds"].as_array().unwrap().len(), 1);
        assert_eq!(status["holds"][0]["objective"], new.as_str());
        assert_eq!(status["holds"][0]["mode"], json!(mode));
        assert_eq!(
            fresh.intake_status(&v)?["cursor"]["issue_hold"],
            json!(mode)
        );
        assert_eq!(fresh.reward_status()?["state"], "unanswered");
        let events = fresh.db.records(&p, &fresh.db.record_ids(&p)?)?;
        let encoded = serde_json::to_string(&events)?;
        assert!(!encoded.contains("issue_hold") && !encoded.contains(&cursor.grant));
        fresh.disable_intake(&p, grant)?;
        let reopened = Runtime::new(fresh.db.clone(), fresh.home.clone(), None)?;
        assert_eq!(
            reopened.farm_request(FarmRequest::Status)?["holds"],
            status["holds"]
        );
    }
    Ok(())
}

#[tokio::test]
async fn stale_payment_consent_during_a_poll_cannot_create_or_downgrade_an_issue() -> Result<()> {
    let (_dir, rt, p) = fixture()?;
    let api = Fake::default();
    enable_terms(&rt, &p, &api, Some(Mode::Funded)).await?;
    let (view, mut cursor, feed, slots) = rt.prepare(&p, true)?.unwrap();
    let before = rt.db.record_ids(&p)?;
    let mut changed = cursor.clone();
    for mode in [None, Some(Mode::Reward)] {
        changed.issue_hold = mode;
        rt.db.set_local(&key(&p), &changed)?;
        assert!(
            rt.import_page(&view, &mut cursor, &feed, slots, &api)
                .await
                .is_err()
        );
        assert!(rt.prepare(&p, true).is_err());
        assert!(rt.intake_status(&view)?["hold"].is_string());
        assert_eq!(rt.db.record_ids(&p)?, before);
        assert_eq!(rt.farm_request(FarmRequest::Status)?["holds"], json!([]));
        assert_eq!(farm::Queue::load(&rt.db)?.status()["holds"], json!([]));
    }
    Ok(())
}
