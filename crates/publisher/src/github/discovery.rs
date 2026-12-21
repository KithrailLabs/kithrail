//! Resolve only the repositories the owner has already pinned. Name-based
//! tokens are read-only. A proposal still has to pass the separate inspection
//! with repository IDs and a second live check when an owner grants access.
use super::*;
use std::collections::BTreeSet;

pub(super) enum Scope {
    Names(Vec<String>),
    Ids { ids: Vec<u64>, read_only: bool },
}

pub(super) async fn issue_token(
    client: &Transport,
    jwt: Zeroizing<String>,
    installation: u64,
    scope: Scope,
) -> Result<HeaderValue> {
    let (mut body, read_only) = match scope {
        Scope::Names(names) => {
            ensure!(
                !names.is_empty() && names.len() <= 100,
                "missing repository selection"
            );
            (json!({"repositories":names}), true)
        }
        Scope::Ids { ids, read_only } => {
            ensure!(
                !ids.is_empty() && ids.len() <= 100 && !ids.contains(&0),
                "missing repository IDs"
            );
            (json!({"repository_ids":ids}), read_only)
        }
    };
    let access = if read_only { "read" } else { "write" };
    let requested = json!({"contents":access,"pull_requests":access,
        "checks":"read","administration":"read","statuses":"read"});
    body["permissions"] = requested.clone();
    let mut login = api(
        client,
        &bearer(&jwt)?,
        Method::POST,
        &format!("/app/installations/{installation}/access_tokens"),
        Some(body),
        false,
    )
    .await?;
    let Value::String(value) = login["token"].take() else {
        bail!("GitHub App installation unavailable")
    };
    let token = Zeroizing::new(value);
    ensure!(!token.is_empty(), "missing GitHub App installation token");
    let granted = login["permissions"]
        .as_object()
        .context("GitHub omitted the effective installation permissions")?;
    ensure!(
        requested
            .as_object()
            .unwrap()
            .iter()
            .all(|(key, level)| granted.get(key) == Some(level))
            && granted.iter().all(|(key, level)| level == "none"
                || (key == "metadata" && level == "read")
                || requested.get(key) == Some(level)),
        "GitHub returned unexpected permissions for this operation"
    );
    bearer(&token)
}

fn selection(repos: &[Repository]) -> Result<Vec<String>> {
    ensure!(
        (1..=100).contains(&repos.len()),
        "select project repositories"
    );
    let mut owner = None;
    let mut seen = BTreeSet::new();
    let mut names = vec![];
    for repo in repos {
        let (account, name) = repo
            .remote
            .split_once('/')
            .context("expected GitHub owner/repository")?;
        ensure!(
            valid_name(account)
                && valid_name(name)
                && branch_name(&repo.branch)
                && !repo.remote.contains("..")
                && !repo.branch.contains(".."),
            "invalid GitHub repository or branch"
        );
        let first = *owner.get_or_insert(account);
        ensure!(
            first.eq_ignore_ascii_case(account),
            "one GitHub App installation must cover the project repositories"
        );
        ensure!(
            seen.insert(name.to_ascii_lowercase()),
            "duplicate publication target"
        );
        names.push(name.to_owned());
    }
    Ok(names)
}

fn protection(r: &Repository, config: &Value, required: &Value) -> Result<Protection> {
    ensure!(
        required["strict"] == true,
        "enable strict required status checks for the selected branch"
    );
    let mut checks = Map::new();
    for item in required["checks"]
        .as_array()
        .context("require status checks pinned to GitHub Apps")?
    {
        let context = item["context"]
            .as_str()
            .context("missing required check name")?;
        let app = item["app_id"]
            .as_u64()
            .filter(|id| *id > 0)
            .context("pin the required check to a specific GitHub App")?;
        ensure!(
            !context.trim().is_empty()
                && context.len() <= 512
                && !context.chars().any(char::is_control)
                && checks.insert(context.into(), app).is_none(),
            "invalid or ambiguous check name"
        );
    }
    ensure!(
        !checks.is_empty(),
        "require at least one check from a pinned GitHub App"
    );
    let rules = Protection {
        repository_id: config["id"]
            .as_u64()
            .filter(|n| *n > 0)
            .context("missing GitHub repository ID")?,
        visibility: serde_json::from_value(config["visibility"].clone())
            .context("missing GitHub repository visibility")?,
        remote: r.remote.clone(),
        branch: r.branch.clone(),
        checks,
    };
    verify_repository(config, &rules)?;
    verify_producers(required, &rules)?;
    Ok(rules)
}

impl GitHub {
    pub async fn discover(app: Discovery, node: &str, v: &View, p: &Policy) -> Result<Enrollment> {
        app.check(node, v, p)?;
        let names = selection(&v.spec.repos)?;
        let (client, jwt) = Self::credentials(app)?;
        let repositories = resolve(&client, jwt, app, &v.spec.repos, names).await?;
        let enrollment = Enrollment {
            app_id: app.app_id,
            installation_id: app.installation_id,
            expires: app.expires,
            project: v.project.clone(),
            node: node.into(),
            repositories,
        };
        enrollment.check_scope(node, v, p)?;
        Ok(enrollment)
    }
}

pub(super) async fn resolve(
    client: &Transport,
    jwt: Zeroizing<String>,
    app: Discovery,
    repos: &[Repository],
    names: Vec<String>,
) -> Result<Map<Protection>> {
    ensure!(
        app.expires > now() && names == selection(repos)?,
        "stale publication targets"
    );
    let token = issue_token(client, jwt, app.installation_id, Scope::Names(names)).await?;
    let mut targets = Map::new();
    for repo in repos {
        ensure!(app.expires > now(), "publisher inspection expired");
        let root = format!("/repos/{}", repo.remote);
        let config = api(client, &token, Method::GET, &root, None, false).await?;
        let path = format!(
            "{root}/branches/{}/protection/required_status_checks",
            repo.branch.replace('/', "%2F")
        );
        let required = api(client, &token, Method::GET, &path, None, true).await?;
        ensure!(
            !required.is_null(),
            "no visible required checks for {} on {}. Verify branch protection and the App’s read access",
            repo.remote,
            repo.branch
        );
        let rules = protection(repo, &config, &required)?;
        ensure!(
            targets.insert(repo.name.clone(), rules).is_none(),
            "duplicate repository entry"
        );
    }
    Ok(targets)
}
