//! Authenticated GitHub REST client. The installation token is scoped to the
//! enrolled repository IDs and is never written to disk, logs, events or VMs.
use super::*;
mod discovery;
mod tree;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use reqwest::{Client, Method, StatusCode, header::HeaderValue};
use std::time::Duration;
use zeroize::Zeroizing;

pub struct GitHub {
    enrollment: Enrollment,
    client: Transport,
    token: HeaderValue,
    read_only: bool,
    source: Option<(Id, Issue)>,
}
struct Transport {
    http: Client,
    #[cfg(test)]
    fixture: Option<std::net::SocketAddr>,
}
impl Transport {
    fn endpoint(&self, path: &str) -> String {
        #[cfg(test)]
        if let Some(addr) = self.fixture {
            assert!(addr.ip().is_loopback());
            return format!("http://{addr}{path}");
        }
        format!("https://api.github.com{path}")
    }
}
/// Reject an unreadable GitHub App key before a create-only import fills
/// its credential-store slot. This never connects to GitHub.
pub fn validate_app_key(pem: &[u8]) -> Result<()> {
    EncodingKey::from_rsa_pem(pem)
        .map_err(|_| anyhow::anyhow!("expected a GitHub App private key in PEM format"))?;
    Ok(())
}

fn bearer(token: &str) -> Result<HeaderValue> {
    let value = Zeroizing::new(format!("Bearer {token}"));
    let mut out = HeaderValue::from_str(&value)?;
    out.set_sensitive(true);
    Ok(out)
}
async fn api(
    client: &Transport,
    auth: &HeaderValue,
    method: Method,
    path: &str,
    body: Option<Value>,
    optional: bool,
) -> Result<Value> {
    ensure!(
        path.starts_with('/') && !path.contains("..") && !path.contains('#'),
        "invalid API route"
    );
    let mut r = client
        .http
        .request(method, client.endpoint(path))
        .header("Authorization", auth.clone())
        .header("X-GitHub-Api-Version", "2026-03-10")
        .header("Accept", "application/vnd.github+json");
    if let Some(payload) = body {
        r = r.json(&payload);
    }
    let mut response = r.send().await?;
    if optional && response.status() == StatusCode::NOT_FOUND {
        return Ok(Value::Null);
    }
    ensure!(
        response.status().is_success(),
        "GitHub rejected publication step with HTTP {}",
        response.status().as_u16()
    );
    let mut bytes = Zeroizing::new(vec![]);
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 16 * 1024 * 1024,
            "oversized GitHub response"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&bytes)?)
}
fn sha(data: &Value) -> Result<Id> {
    Ok(data
        .as_str()
        .filter(|s| git_hash(s))
        .context("missing Git SHA")?
        .to_owned())
}
fn verify_merge(stage: &Stage, revision: &str, merge: &Value, head: &Value) -> Result<()> {
    ensure!(
        sha(&merge["sha"])? == revision && sha(&head["sha"])? == stage.head,
        "unexpected commit lookup"
    );
    ensure!(
        merge["parents"][0]["sha"] == stage.base
            && merge["parents"][1]["sha"] == stage.head
            && merge["parents"].as_array().is_some_and(|p| p.len() == 2)
            && head["parents"].as_array().is_some_and(|p| p.len() == 1)
            && head["parents"][0]["sha"] == stage.base,
        "unexpected merge parents, reconciliation required"
    );
    ensure!(
        sha(&merge["tree"]["sha"])? == sha(&head["tree"]["sha"])?,
        "merged tree differs from reviewed tree"
    );
    Ok(())
}
fn verify_repository(config: &Value, rules: &Protection) -> Result<()> {
    ensure!(
        config["id"] == rules.repository_id
            && config["full_name"]
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(&rules.remote))
            && config["archived"] == false
            && config["disabled"] == false
            && config["allow_merge_commit"] == true,
        "unexpected or unavailable repository"
    );
    let visibility = serde_json::from_value::<Visibility>(config["visibility"].clone())
        .context("missing or unknown GitHub repository visibility")?;
    ensure!(
        visibility == rules.visibility && config["private"] == (visibility != Visibility::Public),
        "repository visibility differs from publisher enrollment, inspect it before publishing"
    );
    Ok(())
}

fn pull_body(candidate: &Candidate) -> Result<String> {
    // A check name can identify a private tool, project or sibling repository.
    // Publish the verifiable receipts alone. The project keeps their labels.
    ensure!(
        valid_hash(&candidate.id)
            && valid_hash(&candidate.artifact)
            && candidate.checks.iter().all(|f| valid_hash(&f.proof)),
        "invalid publication receipt"
    );
    let receipts = candidate
        .checks
        .iter()
        .map(|f| format!("* `{}`", f.proof))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(format!(
        "Candidate `{}`\n\nApproved artifact `{}`\n\nValidation receipts\n\n{receipts}",
        candidate.id, candidate.artifact
    ))
}

fn verify_protection(protection: &Value, required: &Value, expected: &Protection) -> Result<()> {
    ensure!(
        protection["required_status_checks"].is_object()
            && required["strict"] == true
            && protection["enforce_admins"]["enabled"] == true
            && protection["allow_force_pushes"]["enabled"] == false
            && protection["allow_deletions"]["enabled"] == false
            && protection["lock_branch"]["enabled"] != true
            && protection["required_linear_history"]["enabled"] != true,
        "insufficient or incompatible branch protection"
    );
    // The branch summary can omit strictness or producer IDs. Use the
    // dedicated endpoint for the actual check requirements. Fail closed when
    // only a context label is available or the two readings disagree.
    let summary = &protection["required_status_checks"];
    if let Some(strict) = summary.get("strict") {
        ensure!(*strict == true, "branch checks changed");
    }
    for representation in [summary, required] {
        // Some responses include a list of names in addition to the
        // App-bound checks. An extra classic status would otherwise be
        // delegated to GitHub's broader definition of a passing result.
        if let Some(names) = representation.get("contexts") {
            ensure!(
                names
                    .as_array()
                    .is_some_and(|list| list.iter().all(|name| name
                        .as_str()
                        .is_some_and(|s| expected.checks.contains_key(s)))),
                "required status contexts changed since enrollment"
            );
        }
    }
    if summary.get("checks").is_some() {
        verify_producers(summary, expected)?;
    }
    verify_producers(required, expected)
}
fn verify_producers(required: &Value, expected: &Protection) -> Result<()> {
    let configured = required["checks"]
        .as_array()
        .context("expected required checks pinned to GitHub Apps")?;
    // Every enrolled pair must occur exactly once. Additional checks
    // also need explicit enrollment and successful current-head results.
    ensure!(
        !expected.checks.is_empty() && configured.len() == expected.checks.len(),
        "required checks changed since enrollment"
    );
    let mut remaining = expected.checks.clone();
    for check in configured {
        let name = check["context"].as_str().context("missing check name")?;
        let app = check["app_id"].as_u64().context("missing check source")?;
        ensure!(
            app > 0 && remaining.remove(name) == Some(app),
            "required check or source changed"
        );
    }
    Ok(())
}
fn verify_runs(data: &Value, rules: &Protection, head: &str) -> Result<Status> {
    let runs = data["check_runs"]
        .as_array()
        .context("missing remote checks")?;
    ensure!(
        data["total_count"].as_u64() == Some(runs.len() as u64),
        "incomplete remote check set"
    );
    let mut status = Status::Ready;
    for (name, app) in &rules.checks {
        let mut matching = runs
            .iter()
            .filter(|r| r["name"] == *name && r["app"]["id"] == *app && r["head_sha"] == head);
        let Some(run) = matching.next() else {
            return Ok(Status::Waiting);
        };
        if matching.next().is_some() || run["status"] != "completed" {
            return Ok(Status::Waiting);
        }
        // Only an explicit failure is corrective evidence. Skips, neutral
        // results and cancelled jobs cannot authorize a merge or a rewrite.
        if run["conclusion"] == "failure" {
            let run_id = run["id"]
                .as_u64()
                .filter(|id| *id != 0)
                .context("missing failed check run ID")?;
            status = Status::CheckFailed(FailedCheck {
                app_id: *app,
                run_id,
            });
        } else {
            ensure!(run["conclusion"] == "success", "remote check failed");
        }
    }
    Ok(status)
}

impl GitHub {
    /// Only the original, unsteered issue may be linked. Never send the
    /// report, generated text or a cross-repository reference to a PR.
    pub fn with_origin(mut self, v: &View, c: &Candidate) -> Self {
        self.source = match v.tasks.get(&c.task) {
            Some(t) if t.revision == 1 => match v.origins.get(&t.objective) {
                Some(Origin::Github { issue }) => Some((c.id.clone(), issue.clone())),
                _ => None,
            },
            _ => None,
        };
        self
    }
    fn description(&self, r: &Repository, c: &Candidate) -> Result<String> {
        let mut text = pull_body(c)?;
        if let Some((candidate, issue)) = &self.source
            && candidate == &c.id
        {
            let rules = self.rules(r)?;
            if rules.visibility == Visibility::Public
                && rules.remote == issue.remote
                && rules.repository_id.to_string() == issue.repository_id
            {
                text.push_str(&format!("\n\nRefs #{}", issue.number));
            }
        }
        Ok(text)
    }
    pub async fn connect(enrollment: &Enrollment) -> Result<Self> {
        Self::access(enrollment, false).await
    }
    /// The receipt watcher has no write token, even for an enrolled publisher.
    pub async fn receipt_reader(enrollment: &Enrollment) -> Result<Self> {
        Self::access(enrollment, true).await
    }
    /// Request a separate, read-only installation token. Never pass a token
    /// or the GitHub App private key to the dashboard, guests or peers.
    pub async fn inspect_setup(
        enrollment: &Enrollment,
        spec: &ProjectSpec,
        pending: Option<&Candidate>,
    ) -> Result<Map<Id>> {
        let session = Self::access(enrollment, true).await?;
        session.inspect_branches(spec, pending).await
    }
    /// A publisher grant can expire between the source and consumer merges.
    /// Permit re-enrollment only at the original base or the exact confirmed
    /// two-parent merge for this candidate. Inspect silently lost replies too.
    async fn inspect_branches(
        &self,
        spec: &ProjectSpec,
        pending: Option<&Candidate>,
    ) -> Result<Map<Id>> {
        ensure!(
            self.read_only,
            "use a read-only token for publisher inspection"
        );
        let mut revisions = Map::new();
        let mut unmerged = false;
        for repo in &spec.repos {
            let mut checked = repo.clone();
            if let Some(c) = pending
                && c.changes.contains(&repo.name)
                && let Some(stage) = c.staged.get(&repo.name)
            {
                ensure!(
                    stage.repo == repo.name
                        && stage.base == repo.revision
                        && stage.pr > 0
                        && git_hash(&stage.head),
                    "wrong revision in publication journal"
                );
                match self.inspect(repo, c, stage).await? {
                    Status::Merged(sha) => {
                        ensure!(
                            !unmerged && stage.merge.as_ref().is_none_or(|m| *m == sha),
                            "unexpected or out-of-order merge in publication journal"
                        );
                        checked.revision = sha;
                        self.base(&checked).await?;
                    }
                    // inspect already verifies strict protection and the original base.
                    Status::Waiting | Status::Ready | Status::CheckFailed(_) => unmerged = true,
                }
            } else {
                unmerged |= pending.is_some_and(|c| c.changes.contains(&repo.name));
                self.base(repo).await?;
            }
            revisions.insert(checked.name, checked.revision);
        }
        Ok(revisions)
    }
    async fn access(enrollment: &Enrollment, read_only: bool) -> Result<Self> {
        let (client, jwt) = Self::credentials(Discovery::from(enrollment))?;
        Self::issue(enrollment, client, jwt, read_only).await
    }
    fn credentials(app: Discovery) -> Result<(Transport, Zeroizing<String>)> {
        let key = kithrail_identity::vault_get(&app.alias())?;
        let private_key =
            EncodingKey::from_rsa_pem(key.as_bytes()).context("invalid GitHub App signing key")?;
        let issued = now();
        let jwt = Zeroizing::new(encode(
            &Header::new(Algorithm::RS256),
            &json!({"iat":issued.saturating_sub(60),"exp":issued+480,"iss":app.app_id.to_string()}),
            &private_key,
        )?);
        let client = Client::builder()
            .user_agent(concat!("Kithrail/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .https_only(true)
            .timeout(Duration::from_secs(40))
            .build()?;
        Ok((
            Transport {
                http: client,
                #[cfg(test)]
                fixture: None,
            },
            jwt,
        ))
    }
    async fn issue(
        enrollment: &Enrollment,
        client: Transport,
        jwt: Zeroizing<String>,
        read_only: bool,
    ) -> Result<Self> {
        let issued = now();
        let ids: Vec<_> = enrollment
            .repositories
            .values()
            .map(|r| r.repository_id)
            .collect();
        ensure!(
            !ids.is_empty() && ids.len() <= 100 && enrollment.expires > issued,
            "no GitHub App authorization"
        );
        let token = discovery::issue_token(
            &client,
            jwt,
            enrollment.installation_id,
            discovery::Scope::Ids { ids, read_only },
        )
        .await?;
        Ok(Self {
            client,
            token,
            enrollment: enrollment.clone(),
            read_only,
            source: None,
        })
    }
    fn rules(&self, r: &Repository) -> Result<&Protection> {
        let entry = self
            .enrollment
            .repositories
            .get(&r.name)
            .context("unknown GitHub App installation scope")?;
        ensure!(
            r.remote == entry.remote && r.branch == entry.branch && self.enrollment.expires > now(),
            "GitHub authority expired or changed"
        );
        Ok(entry)
    }
    async fn verify_destination(&self, r: &Repository) -> Result<()> {
        let rules = self.rules(r)?;
        let config = api(
            &self.client,
            &self.token,
            Method::GET,
            &format!("/repos/{}", r.remote),
            None,
            false,
        )
        .await?;
        verify_repository(&config, rules)
    }

    async fn request(
        &self,
        r: &Repository,
        m: Method,
        path: &str,
        body: Option<Value>,
        optional: bool,
    ) -> Result<Value> {
        self.rules(r)?;
        ensure!(
            !self.read_only || m == Method::GET,
            "setup checks cannot modify repositories"
        );
        // Even an unreferenced Git blob can disclose private content. Pin the
        // destination again immediately before *each* write, including retries.
        if m != Method::GET {
            self.verify_destination(r).await?;
            self.rules(r)?;
        }
        api(
            &self.client,
            &self.token,
            m,
            &format!("/repos/{}{path}", r.remote),
            body,
            optional,
        )
        .await
    }
    async fn read(&self, r: &Repository, path: &str) -> Result<Value> {
        self.request(r, Method::GET, path, None, false).await
    }
    async fn create(&self, r: &Repository, path: &str, payload: Value) -> Result<Value> {
        self.request(r, Method::POST, path, Some(payload), false)
            .await
    }
    async fn base(&self, r: &Repository) -> Result<()> {
        let rules = self.rules(r)?;
        self.verify_destination(r).await?;
        let path = format!("/branches/{}/protection", r.branch.replace('/', "%2F"));
        let protection = self.read(r, &path).await?;
        let required = self
            .read(r, &format!("{path}/required_status_checks"))
            .await?;
        verify_protection(&protection, &required, rules)?;
        let remote = self
            .read(r, &format!("/git/ref/heads/{}", r.branch))
            .await?;
        ensure!(
            remote["object"]["sha"] == r.revision,
            "the base revision has moved"
        );
        Ok(())
    }
    async fn pinned_pull(&self, r: &Repository, c: &Candidate, stage: &Stage) -> Result<Value> {
        let pr = self.read(r, &format!("/pulls/{}", stage.pr)).await?;
        ensure!(
            pr["number"] == stage.pr
                && pr["base"]["ref"] == r.branch
                && pr["head"]["ref"] == format!("kithrail/{}", c.id)
                && pr["head"]["sha"] == stage.head
                && pr["base"]["repo"]["id"] == self.rules(r)?.repository_id
                && pr["head"]["repo"]["id"] == self.rules(r)?.repository_id,
            "pull request identity changed"
        );
        Ok(pr)
    }
    async fn required_runs(&self, r: &Repository, stage: &Stage) -> Result<Status> {
        let runs = self
            .read(
                r,
                &format!(
                    "/commits/{}/check-runs?filter=latest&per_page=100",
                    stage.head
                ),
            )
            .await?;
        verify_runs(&runs, self.rules(r)?, &stage.head)
    }
    async fn confirm_merge(&self, r: &Repository, stage: &Stage, revision: Id) -> Result<Id> {
        let merge = self.read(r, &format!("/git/commits/{revision}")).await?;
        let head = self
            .read(r, &format!("/git/commits/{}", stage.head))
            .await?;
        verify_merge(stage, &revision, &merge, &head)?;
        Ok(revision)
    }
}

#[async_trait]
impl Forge for GitHub {
    async fn verify_base(&self, repo: &Repository) -> Result<()> {
        self.base(repo).await
    }
    async fn stage(&self, r: &Repository, c: &Candidate, changes: &ChangeSet) -> Result<Stage> {
        let body = self.description(r, c)?;
        self.base(r).await?;
        let (tree, expected) = self.reviewed_tree(r, changes).await?;
        let mut entries = vec![];
        for change in changes.changes.iter().filter(|chg| chg.repo == r.name) {
            let item = if let Some(data) = &change.data {
                let blob = self
                    .create(r, "/git/blobs", json!({"content":data,"encoding":"base64"}))
                    .await?;
                let oid = sha(&blob["sha"])?;
                ensure!(
                    oid == kithrail_project::blob_hash(&change.bytes()?.unwrap()),
                    "GitHub recorded a different blob"
                );
                Value::String(oid)
            } else {
                Value::Null
            };
            entries.push(json!({"path":change.path,"mode":if change.executable{"100755"}else{"100644"},"type":"blob","sha":item}));
        }
        ensure!(!entries.is_empty(), "no changes in repository");
        let result = self
            .create(r, "/git/trees", json!({"base_tree":tree,"tree":entries}))
            .await?;
        let tree_id = sha(&result["sha"])?;
        ensure!(
            tree_id == expected,
            "staged Git tree differs from reviewed change"
        );
        let branch = format!("kithrail/{}", c.id);
        let existing = self
            .request(
                r,
                Method::GET,
                &format!("/git/ref/heads/{branch}"),
                None,
                true,
            )
            .await?;
        let head = if existing.is_null() {
            let commit=self.create(r,"/git/commits",json!({"message":format!("Kithrail candidate {}",c.id),"tree":tree_id,"parents":[r.revision]})).await?;
            let oid = tree::confirm_head(&commit, &expected, &r.revision)?;
            self.create(
                r,
                "/git/refs",
                json!({"ref":format!("refs/heads/{branch}"),"sha":oid}),
            )
            .await?;
            oid
        } else {
            let oid = sha(&existing["object"]["sha"])?;
            let commit = self.read(r, &format!("/git/commits/{oid}")).await?;
            ensure!(
                tree::confirm_head(&commit, &expected, &r.revision)? == oid,
                "candidate branch collision"
            );
            oid
        };
        let owner = r.remote.split_once('/').unwrap().0;
        let found = self
            .read(
                r,
                &format!("/pulls?state=all&head={owner}:{branch}&base={}", r.branch),
            )
            .await?;
        let items = found.as_array().context("unexpected pull request list")?;
        ensure!(items.len() <= 1, "ambiguous candidate branch");
        let pull = if let Some(known) = items.first() {
            known.clone()
        } else {
            self.create(
                r,
                "/pulls",
                json!({
                    "title":format!("Kithrail • verified change {}", &c.id[..12]),
                    "head":branch, "base":r.branch, "maintainer_can_modify":false, "body":body
                }),
            )
            .await?
        };
        ensure!(
            pull["head"]["sha"] == head && pull["base"]["ref"] == r.branch,
            "staged pull request diverged"
        );
        Ok(Stage {
            repo: r.name.clone(),
            base: r.revision.clone(),
            head,
            pr: pull["number"].as_u64().context("missing pull number")?,
            merge: None,
        })
    }
    async fn verify_staged(
        &self,
        r: &Repository,
        stage: &Stage,
        changes: &ChangeSet,
    ) -> Result<()> {
        let (_, expected) = self.reviewed_tree(r, changes).await?;
        let head = self
            .read(r, &format!("/git/commits/{}", stage.head))
            .await?;
        ensure!(
            tree::confirm_head(&head, &expected, &r.revision)? == stage.head,
            "staged revision changed"
        );
        Ok(())
    }
    async fn confirm_closed(
        &self,
        r: &Repository,
        c: &Candidate,
        stage: &Stage,
        failure: &FailedPublication,
    ) -> Result<bool> {
        ensure!(
            self.read_only
                && digest(&self.enrollment) == failure.enrollment
                && c.id == failure.candidate
                && c.staged.get(&r.name) == Some(stage)
                && stage.repo == r.name
                && stage.base == r.revision
                && stage.merge.is_none(),
            "closure inspection requires the original enrollment and unmerged stage"
        );
        let pr = self.pinned_pull(r, c, stage).await?;
        if pr["state"] == "open" {
            return Ok(false);
        }
        ensure!(
            pr["state"] == "closed"
                && pr["merged"] == false
                && pr.get("merged_at").is_some_and(Value::is_null)
                && pr["closed_at"].as_str().is_some_and(|s| !s.is_empty())
                && pr["base"]["sha"] == stage.base,
            "pull request was merged or its closure is uncertain"
        );
        let reference = self
            .read(r, &format!("/git/ref/heads/kithrail/{}", c.id))
            .await?;
        ensure!(
            reference["ref"] == format!("refs/heads/kithrail/{}", c.id)
                && reference["object"]["type"] == "commit"
                && reference["object"]["sha"] == stage.head,
            "original stage head changed"
        );
        if r.name == failure.repo {
            let failed = FailedCheck {
                app_id: failure.app_id,
                run_id: failure.run_id,
            };
            ensure!(
                self.required_runs(r, stage).await? == Status::CheckFailed(failed),
                "original required check failure no longer confirmed"
            );
        }
        Ok(true)
    }
    async fn inspect(&self, r: &Repository, c: &Candidate, stage: &Stage) -> Result<Status> {
        let pr = self.pinned_pull(r, c, stage).await?;
        if pr["merged"] == true {
            return Ok(Status::Merged(
                self.confirm_merge(r, stage, sha(&pr["merge_commit_sha"])?)
                    .await?,
            ));
        }
        ensure!(
            pr["merged"] == false
                && pr["state"] == "open"
                && stage.merge.is_none()
                && pr["base"]["sha"] == stage.base,
            "closed or stale pull request"
        );
        self.base(r).await?;
        let checks = self.required_runs(r, stage).await?;
        if pr["draft"] != false {
            return Ok(Status::Waiting);
        }
        if checks == Status::Ready && (pr["mergeable"] != true || pr["mergeable_state"] != "clean")
        {
            return Ok(Status::Waiting);
        }
        Ok(checks)
    }
    async fn merge(&self, r: &Repository, c: &Candidate, stage: &Stage) -> Result<Id> {
        ensure!(valid_hash(&c.id), "invalid candidate ID");
        let body = json!({"sha":stage.head,"merge_method":"merge","commit_title":format!("Merge verified Kithrail candidate {}",c.id)});
        let reply = self
            .request(
                r,
                Method::PUT,
                &format!("/pulls/{}/merge", stage.pr),
                Some(body),
                false,
            )
            .await?;
        ensure!(
            reply["merged"] == true,
            "GitHub did not merge this revision"
        );
        self.confirm_merge(r, stage, sha(&reply["sha"])?).await
    }
}
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visibility_is_explicit_and_part_of_the_approved_scope() -> Result<()> {
        let legacy =
            json!({"repository_id":7,"remote":"team/repo","branch":"main","checks":{"ci":1}});
        let mut rules: Protection = serde_json::from_value(legacy.clone())?;
        assert_eq!(rules.visibility, Visibility::Private);
        let legacy_digest = digest(&rules);
        let mut public = legacy;
        public["visibility"] = json!("public");
        let explicit = serde_json::from_value::<Protection>(public.clone())?;
        assert_ne!(digest(&explicit), legacy_digest);
        public["visibility"] = json!("unlisted");
        assert!(serde_json::from_value::<Protection>(public).is_err());
        for (label, visibility) in [
            ("private", Visibility::Private),
            ("internal", Visibility::Internal),
            ("public", Visibility::Public),
        ] {
            let config = json!({"id":7,"full_name":"Team/Repo","archived":false,"disabled":false,
                "allow_merge_commit":true,"visibility":label,"private":visibility!=Visibility::Public});
            for expected in [
                Visibility::Private,
                Visibility::Internal,
                Visibility::Public,
            ] {
                rules.visibility = expected;
                assert_eq!(
                    verify_repository(&config, &rules).is_ok(),
                    visibility == expected
                );
            }
            rules.visibility = visibility;
            for key in [
                "visibility",
                "private",
                "id",
                "full_name",
                "archived",
                "disabled",
                "allow_merge_commit",
            ] {
                let mut missing = config.clone();
                missing.as_object_mut().unwrap().remove(key);
                assert!(verify_repository(&missing, &rules).is_err());
            }
            for (key, changed) in [
                ("visibility", json!("unknown")),
                ("private", json!(visibility == Visibility::Public)),
                ("id", json!(8)),
                ("full_name", json!("team/other")),
                ("archived", json!(true)),
                ("disabled", json!(true)),
                ("allow_merge_commit", json!(false)),
            ] {
                let mut altered = config.clone();
                altered[key] = changed;
                assert!(verify_repository(&altered, &rules).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn accepted_merge_has_the_reviewed_tree_and_exact_parents() {
        let stage = Stage {
            repo: "app".into(),
            base: "1".repeat(40),
            head: "2".repeat(40),
            pr: 1,
            merge: None,
        };
        let revision = "3".repeat(40);
        let tree = "4".repeat(40);
        let head = json!({"sha":stage.head,"tree":{"sha":tree},"parents":[{"sha":stage.base}]});
        let mut merge = json!({"sha":revision,"tree":{"sha":tree},"parents":[{"sha":stage.base},{"sha":stage.head}]});
        assert!(verify_merge(&stage, &revision, &merge, &head).is_ok());
        merge["tree"]["sha"] = json!("5".repeat(40));
        assert!(verify_merge(&stage, &revision, &merge, &head).is_err());
        merge["tree"]["sha"] = json!(tree);
        merge["parents"][0]["sha"] = json!("6".repeat(40));
        assert!(verify_merge(&stage, &revision, &merge, &head).is_err());
    }
    #[test]
    fn added_removed_or_reassigned_checks_require_reviewing_enrollment() {
        let rules = Protection {
            repository_id: 9,
            visibility: Visibility::Private,
            remote: "team/repo".into(),
            branch: "main".into(),
            checks: Map::from([("unit".into(), 10), ("integration".into(), 11)]),
        };
        let branch = json!({
            "required_status_checks":{"contexts":["unit", "integration"]},
            "enforce_admins":{"enabled":true}, "allow_force_pushes":{"enabled":false},
            "allow_deletions":{"enabled":false}
        });
        let checks = json!({"strict":true, "checks":[
            {"context":"integration","app_id":11}, {"context":"unit","app_id":10}
        ]});
        assert!(verify_protection(&branch, &checks, &rules).is_ok());
        let extra = json!({"context":"coverage","app_id":12});
        let mut expanded = checks.clone();
        expanded["checks"].as_array_mut().unwrap().push(extra);
        assert!(verify_protection(&branch, &expanded, &rules).is_err());
        let mut changed = branch.clone();
        changed["required_status_checks"] = expanded;
        assert!(verify_protection(&changed, &checks, &rules).is_err());
        for contexts in [
            json!(["unit", "integration", "coverage"]),
            json!(null),
            json!([5]),
        ] {
            changed["required_status_checks"] = json!({"contexts":contexts});
            assert!(verify_protection(&changed, &checks, &rules).is_err());
            let mut changed_checks = checks.clone();
            changed_checks["contexts"] = contexts;
            assert!(verify_protection(&branch, &changed_checks, &rules).is_err());
        }
        for check in [
            checks["checks"][0].clone(),
            json!({"context":"unit","app_id":-1}),
            json!({"context":"unit"}),
            json!({"context":"unit","app_id":12}),
        ] {
            let mut different = checks.clone();
            different["checks"][1] = check;
            assert!(verify_protection(&branch, &different, &rules).is_err());
        }
        let mut fewer = checks.clone();
        fewer["checks"].as_array_mut().unwrap().pop();
        assert!(verify_protection(&branch, &fewer, &rules).is_err());
    }

    #[test]
    fn labels_are_not_proof() {
        let rules = Protection {
            repository_id: 9,
            visibility: Visibility::Private,
            remote: "team/repo".into(),
            branch: "main".into(),
            checks: Map::from([("ci".into(), 10)]),
        };
        let mut protection = json!({"required_status_checks":{"strict":true,"checks":[{"context":"ci","app_id":10}]},"enforce_admins":{"enabled":true},"allow_force_pushes":{"enabled":false},"allow_deletions":{"enabled":false}});
        assert!(
            verify_protection(&protection, &protection["required_status_checks"], &rules).is_ok()
        );
        protection["required_status_checks"]["strict"] = json!(false);
        assert!(
            verify_protection(&protection, &protection["required_status_checks"], &rules).is_err()
        );
        let mut evidence = json!({"total_count":1,"check_runs":[{"head_sha":"head","name":"ci","app":{"id":10},"status":"completed","conclusion":"success"}]});
        assert_eq!(
            verify_runs(&evidence, &rules, "head").unwrap(),
            Status::Ready
        );
        assert_eq!(
            verify_runs(&evidence, &rules, "changed").unwrap(),
            Status::Waiting
        );
        evidence["check_runs"][0]["app"]["id"] = json!(22);
        assert_eq!(
            verify_runs(&evidence, &rules, "head").unwrap(),
            Status::Waiting
        );
        evidence["check_runs"][0]["app"]["id"] = json!(10);
        for conclusion in ["failure", "skipped", "neutral", "cancelled", "timed_out"] {
            evidence["check_runs"][0]["conclusion"] = json!(conclusion);
            assert!(verify_runs(&evidence, &rules, "head").is_err());
        }
        let mut failed = json!({"id":21,"head_sha":"head","name":"ci","app":{"id":10},"status":"completed","conclusion":"failure"});
        let result =
            |run: &Value| verify_runs(&json!({"total_count":1,"check_runs":[run]}), &rules, "head");
        assert_eq!(
            result(&failed).unwrap(),
            Status::CheckFailed(FailedCheck {
                app_id: 10,
                run_id: 21
            })
        );
        for (field, value) in [
            ("head_sha", json!("other")),
            ("app", json!({"id":22})),
            ("status", json!("in_progress")),
        ] {
            let mut stale = failed.clone();
            stale[field] = value;
            assert_eq!(result(&stale).unwrap(), Status::Waiting);
        }
        let duplicate = json!({"total_count":2,"check_runs":[failed,failed]});
        assert_eq!(
            verify_runs(&duplicate, &rules, "head").unwrap(),
            Status::Waiting
        );
        failed["id"] = json!(0);
        assert!(result(&failed).is_err());
        failed["id"] = json!(21);
        let mut missing = rules;
        missing.checks.insert("release".into(), 15);
        let incomplete = json!({"total_count":1,"check_runs":[failed]});
        assert_eq!(
            verify_runs(&incomplete, &missing, "head").unwrap(),
            Status::Waiting
        );
    }
}
