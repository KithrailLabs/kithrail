use super::*;
use serde_json::json;
use std::os::unix::fs::{PermissionsExt, symlink};

// A concurrent fork can inherit the open writer for another test's
// executable until exec, making Linux reject its launch with ETXTBSY.
// Serialize only the fixtures that write and spawn client scripts.
pub(super) static CLI_FIXTURE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn report() -> serde_json::Value {
    json!({"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty",
        "configDirectory":"/test","subscriptionType":"pro","loginExpiresAt":null,
        "email":"private account","orgId":"private organization","other":"private data"})
}

#[test]
fn only_a_verified_plan_is_reported() -> Result<()> {
    let profile = Path::new("/test");
    let read = |value: &serde_json::Value| decode(value.to_string().as_bytes(), Some(0), profile);
    let data = report();
    assert_eq!(
        serde_json::to_value(read(&data)?)?,
        json!({"state":"connected","plan":"pro","expires_at":null})
    );
    for (field, value) in [
        ("authMethod", "api_key"),
        ("authMethod", "oauth_token"),
        ("apiKeySource", "env"),
        ("apiProvider", "bedrock"),
        ("subscriptionType", "free"),
        ("subscriptionType", "unexpected"),
        ("loginExpiresAt", "nonsense"),
    ] {
        let mut invalid = data.clone();
        invalid[field] = json!(value);
        assert_eq!(read(&invalid)?, Status::Unverified);
    }
    assert!(decode(data.to_string().as_bytes(), Some(1), profile).is_err());
    assert!(decode(data.to_string().as_bytes(), Some(0), Path::new("/wrong")).is_err());
    let mut expired = data;
    expired["loginExpiresAt"] = json!("2020-12-31T23:59:59Z");
    assert_eq!(read(&expired)?, Status::Expired);
    expired["loginExpiresAt"] = json!(4_102_444_800_000_i64);
    assert_eq!(
        read(&expired)?,
        Status::Connected {
            plan: Plan::Pro,
            expires_at: Some(4_102_444_800)
        }
    );
    let error = decode(b"malformed private output", Some(1), profile).unwrap_err();
    assert!(!format!("{error:#}").contains("private"));
    Ok(())
}

fn root() -> Result<tempfile::TempDir> {
    let root = tempfile::tempdir()?;
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700))?;
    Ok(root)
}

#[test]
fn another_subscription_cannot_inherit_a_grant_or_pending_request() -> Result<()> {
    let quiet = json!({"account":"claude-included","models":[],"allowance":{"outstanding":{}},
        "in_flight":[],"authorization":null});
    allow_change(&quiet)?;
    for (field, value) in [
        ("account", json!("someone")),
        ("authorization", json!({})),
        ("models", json!([{}])),
        ("in_flight", json!(["call"])),
        ("allowance", json!({"outstanding":{"call":{}}})),
    ] {
        let mut changed = quiet.clone();
        changed[field] = value;
        assert!(allow_change(&changed).is_err());
        changed.as_object_mut().unwrap().remove(field);
        assert!(allow_change(&changed).is_err());
    }
    Ok(())
}

#[test]
fn profile_is_private_unlinked_and_exclusive() -> Result<()> {
    let root = root()?;
    let home = root.path();
    let cli = home.join("fake");
    let open = || Session::open(home, cli.clone());
    let session = open()?;
    let profile = session.profile.clone();
    assert_eq!(profile.metadata()?.mode() & 0o777, 0o700);
    assert!(open().is_err());
    drop(session);
    let settings = profile.join("settings.json");
    fs::write(&settings, b"{}")?;
    assert!(open().is_err());
    fs::remove_file(settings)?;
    let linked = profile.join(".claude.json");
    symlink(home.join("foreign"), &linked)?;
    assert!(open().is_err());
    fs::remove_file(linked)?;
    fs::set_permissions(&profile, fs::Permissions::from_mode(0o755))?;
    assert!(open().is_err());
    fs::rename(&profile, home.join("elsewhere"))?;
    symlink(home.join("elsewhere"), profile)?;
    assert!(open().is_err());
    Ok(())
}

#[test]
fn only_the_official_passive_cache_is_accepted() -> Result<()> {
    let root = root()?;
    let open = || Session::open(root.path(), root.path().join("client"));
    let plugins = open()?.profile.clone().join("plugins");
    let store = plugins.join("store");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&store)?;
    let file = store.join("cc-plugin-agents-md_builtin-123456789abc.json");
    fs::write(&file, br#"{"usage-rows-queued":"{}"}"#)?;
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
    assert!(open().is_ok());
    fs::write(&file, br#"{"hooks":[]}"#)?;
    assert!(open().is_err());
    fs::remove_file(&file)?;
    symlink(root.path(), &file)?;
    assert!(open().is_err());
    fs::remove_file(file)?;
    fs::write(plugins.join("installed_plugins.json"), b"{}")?;
    assert!(open().is_err());
    Ok(())
}

fn fake_cli(home: &Path) -> Result<PathBuf> {
    let cli = home.join("test-client");
    fs::write(
        &cli,
        r#"#!/bin/sh
set -eu
test "$PWD" != "$CLAUDE_CONFIG_DIR"
test -z "${ANTHROPIC_API_KEY:-}${CLAUDE_CODE_OAUTH_TOKEN:-}${ANTHROPIC_BASE_URL:-}${BROWSER:-}"
test "$DISABLE_AUTOUPDATER" = 1
cd "$CLAUDE_CONFIG_DIR"
echo "$*" >> actions
case "$*" in
  "auth status --json")
    if test -f bad; then echo 'private client output' >&2; echo 'malformed private output'; exit 1; fi
    if test -f large; then head -c 40000 /dev/zero; exit 1; fi
    if test -f logged; then
      printf '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","subscriptionType":"pro","configDirectory":"%s"}' "$CLAUDE_CONFIG_DIR"
    else
      printf '{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"%s"}' "$CLAUDE_CONFIG_DIR"
      exit 1
    fi ;;
  "auth login --claudeai")
    echo "private callback" >&2
    if test -f block; then touch started; exec sleep 60; fi
    if test -f invalid; then exit 0; fi
    touch logged ;;
  "auth logout") rm -f logged ;;
  *) exit 9 ;;
esac
"#,
    )?;
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700))?;
    Ok(cli)
}

#[tokio::test]
async fn browser_login_rechecked_idempotent_and_scoped() -> Result<()> {
    let _fixture = CLI_FIXTURE.lock().await;
    let root = root()?;
    let home = root.path();
    let cli = fake_cli(home)?;
    let auth = Auth::default();
    let run = |action| auth.run_with(home, action, std::future::ready(Ok(Some(cli.clone()))));
    let profile = home.join("claude-code-login");
    assert_eq!(run(Action::Status).await?, Status::SignedOut);
    assert!(!profile.exists());
    let connected = Status::Connected {
        plan: Plan::Pro,
        expires_at: None,
    };
    assert_eq!(run(Action::Login).await?, connected);
    assert_eq!(run(Action::Status).await?, connected);
    assert_eq!(run(Action::Login).await?, connected);
    assert_eq!(run(Action::Logout).await?, Status::SignedOut);
    assert_eq!(run(Action::Logout).await?, Status::SignedOut);
    let log = fs::read_to_string(profile.join("actions"))?;
    assert_eq!(log.matches("auth login --claudeai").count(), 1);
    assert_eq!(log.matches("auth logout").count(), 1);
    assert!(!log.contains("--console"));
    for (flag, action) in [
        ("invalid", Action::Login),
        ("bad", Action::Status),
        ("large", Action::Status),
    ] {
        let path = profile.join(flag);
        fs::write(&path, b"")?;
        let error = run(action).await.unwrap_err();
        assert!(!format!("{error:#}").contains("private"), "{error}");
        fs::remove_file(path)?;
    }
    Ok(())
}

#[tokio::test]
async fn pending_login_can_be_cancelled_and_retried() -> Result<()> {
    let _fixture = CLI_FIXTURE.lock().await;
    let root = root()?;
    let home = root.path();
    let cli = fake_cli(home)?;
    let profile = Session::open(home, cli.clone())?.profile;
    fs::write(profile.join("block"), b"")?;
    let auth = Auth::default();
    let login = || {
        auth.run_with(
            home,
            Action::Login,
            std::future::ready(Ok(Some(cli.clone()))),
        )
    };
    let interrupt = async {
        while !profile.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(login().await.is_err());
        auth.cancel();
    };
    let (outcome, ()) = timeout(Duration::from_secs(5), async {
        tokio::join!(login(), interrupt)
    })
    .await?;
    assert!(outcome.unwrap_err().to_string().contains("cancelled"));
    fs::remove_file(profile.join("block"))?;
    assert!(matches!(login().await?, Status::Connected { .. }));
    Ok(())
}
