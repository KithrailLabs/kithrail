use super::*;
use std::cell::{Cell, RefCell};

fn packet(url: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({"url":url,"version":1})).unwrap()
}

#[test]
fn rotation_checks_stable_sdk_owner_and_previous_browser_expiry() -> Result<()> {
    let login: LoginCheck = Arc::new(|user| {
        ensure!(user == Some("15"), "different subscriber");
        Ok(())
    });
    let secret = format!("{PREFIX}150 sample-only");
    slot_matches(None, None)?;
    slot_matches(Some(&secret), Some(150))?;
    assert!(slot_matches(Some(&secret), None).is_err());
    assert!(slot_matches(None, Some(150)).is_err());
    assert!(slot_matches(Some(&secret), Some(151)).is_err());
    assert!(slot_matches(Some("manual"), Some(150)).is_err());
    let account = json!({"owner":15,"version":1});
    renewed(&account, &login, Some(150), 151)?;
    assert!(renewed(&account, &login, Some(150), 149).is_err());
    for owner in [json!(null), json!(16), json!("15"), json!(0)] {
        assert!(renewed(&json!({"version":1,"owner":owner}), &login, Some(150), 151).is_err());
    }
    Ok(())
}

#[test]
fn only_the_exact_official_browser_handshake_is_opened() {
    let challenge = URL_SAFE_NO_PAD.encode([27; 32]);
    let uuid = "01234567-89ab-4cde-af01-23456789abcd";
    let url = format!(
        "https://cursor.com/loginDeepControl?challenge={challenge}&uuid={uuid}&mode=login&redirectTarget=sdk"
    );
    assert_eq!(address(&packet(&url)).unwrap(), url);
    for invalid in [
        url.replace("cursor.com", "cursor.com.untrusted.invalid"),
        url.replace("cursor.com", "user@cursor.com"),
        url.replace("https:", "http:"),
        url.replace("cursor.com", "cursor.com:443"),
        url.replace(&challenge, "secret"),
        url.replace(uuid, "not-a-uuid"),
        format!("{url}&next=untrusted"),
        format!("{url}#other"),
        url.replace("mode=login", "mode=register"),
        url.replace("Target=sdk", "Target=elsewhere"),
        url.replace("Control", "Control/../intro"),
    ] {
        assert!(address(&packet(&invalid)).is_err());
    }
}

#[test]
fn only_fixed_fields_with_a_bounded_lifetime_enter_the_credential_store() -> Result<()> {
    let at = 1_000_000;
    let end = at + 86_400 * 30;
    let receipt = json!({"version":1,"key":"fixture-only","expires_at":end});
    let (saved, expires) = credential(&serde_json::to_vec(&receipt)?, 30, at)?;
    assert_eq!(end, expires);
    let memory = RefCell::new(None);
    let status_saved = save(
        &saved,
        expires,
        || Ok(()),
        |value| {
            *memory.borrow_mut() = Some(value.to_owned());
            Ok(())
        },
    )?;
    assert_eq!(
        status_saved,
        CursorStatus::Browser {
            expires_at: end,
            expired: false
        }
    );
    assert!(!serde_json::to_string(&status_saved)?.contains("fixture"));
    let record = memory.into_inner().unwrap();
    assert_eq!(status(Some(&record), at)?, status_saved);
    assert_eq!(
        status(Some(&record), end)?,
        CursorStatus::Browser {
            expires_at: end,
            expired: true
        }
    );
    assert_eq!(status(None, at)?, CursorStatus::Missing);
    assert_eq!(status(Some("manual-test-key"), at)?, CursorStatus::Manual);
    let issued = Credential::parse(&record)?;
    assert_eq!(issued.usable(at, None)?, "fixture-only");
    assert!(issued.usable(end, None).is_err());
    let included = |expires| Payment::Included {
        account: "owner".into(),
        expires,
        overages_disabled: true,
    };
    assert!(issued.usable(at, Some(&included(end))).is_ok());
    assert!(issued.usable(at, Some(&included(end + 1))).is_err());
    assert!(
        issued
            .usable(
                at,
                Some(&Payment::HardCap {
                    account: "owner".into(),
                    expires: end,
                    non_reloading: true,
                    calls_per_statement: 1,
                    ceiling_micros: 10
                })
            )
            .is_err()
    );
    for invalid in [
        json!({"version":1,"key":"fixture-only","expires_at":end,"email":"private"}),
        json!({"version":1,"key":"fixture-only","expires_at":end+1}),
        json!({"version":1,"key":"fixture-only","expires_at":at}),
        json!({"version":2,"key":"fixture-only","expires_at":end}),
        json!({"version":1,"key":"fixture-only\n","expires_at":end}),
        json!({"key":"fixture-only","error":"private"}),
    ] {
        let reason = credential(&serde_json::to_vec(&invalid)?, 30, at)
            .unwrap_err()
            .to_string();
        assert!(!reason.contains("fixture") && !reason.contains("private"));
    }
    Ok(())
}

#[test]
fn cancellation_existing_entries_and_stale_removals_are_safe() {
    let writes = Cell::new(0usize);
    let write = |_: &str| {
        writes.set(writes.get() + 1);
        Ok(())
    };
    assert!(save("private", 1100, || bail!("permission withdrawn"), write).is_err());
    assert_eq!(writes.get(), 0);
    assert!(save("private", 1100, || Ok(()), |_| bail!("already exists")).is_err());
    let remove = || {
        writes.set(writes.get() + 1);
        Ok(())
    };
    let browser = CursorStatus::Browser {
        expires_at: 1100,
        expired: false,
    };
    for status in [CursorStatus::Missing, CursorStatus::Manual, browser] {
        assert!(forget(status, 1101, remove).is_err());
    }
    assert_eq!(writes.get(), 0);
    assert!(forget(browser, 1100, remove).is_ok());
    assert_eq!(writes.get(), 1);
    for invalid in ["../account", "codex-included", "claude-included", ""] {
        assert!(slot(invalid).is_err());
    }
}

#[tokio::test]
async fn private_reply_is_bounded_and_rejects_partial_frames() -> Result<()> {
    let mut good = &b"ok\n"[..];
    assert_eq!(&*read_frame(&mut good, 4).await?, b"ok");
    for bad in [b"".as_slice(), b"bad", b"huge\n", b"x\ny\n"] {
        let msg = read_frame(&mut &bad[..], 4).await.unwrap_err().to_string();
        assert_eq!(msg, INTERRUPTED);
    }
    Ok(())
}
