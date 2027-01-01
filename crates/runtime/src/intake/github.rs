//! Read-only public issue discovery. Never accept URLs, redirects, injected
//! credentials, pagination links or file attachments from a report.
use super::*;
use reqwest::{Client, StatusCode};

const PAGE_SIZE: usize = 20;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
pub(super) const RETRY: &str = "github-intake-backoff";

#[async_trait::async_trait]
pub(super) trait ReadIssues: Sync {
    async fn repository(&self, remote: &str) -> Result<Value>;
    async fn issues(&self, feed: &IssueFeed, page: u32) -> Result<Value>;
}

pub(super) struct Github<'a> {
    db: &'a Store,
}

impl<'a> Github<'a> {
    pub fn new(db: &'a Store) -> Self {
        Self { db }
    }

    async fn fetch(&self, remote: &str, query: Option<(&IssueFeed, u32)>) -> Result<Value> {
        ensure!(
            remote.split('/').count() == 2 && remote.split('/').all(valid_name),
            "choose an existing project repository"
        );
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(12))
            .build()?;
        let mut url = format!("https://api.github.com/repos/{remote}");
        if let Some((feed, page)) = query {
            url.push_str(&format!(
                "/issues?state=open&sort=created&direction=asc&per_page={PAGE_SIZE}&page={page}"
            ));
            if feed.selection == IssueSelection::Labelled {
                url.push_str("&labels=kithrail");
            }
        }
        budget::reserve(self.db, now())?;
        let mut response = client
            .get(url)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2026-03-10")
            .header("User-Agent", "Kithrail-public-issue-reader")
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("cannot connect to GitHub to check issues"))?;
        budget::observe(self.db, response.headers(), response.status(), now())?;
        ensure!(
            response.status() == StatusCode::OK,
            "public GitHub issue check returned HTTP {}",
            response.status().as_u16()
        );
        let mut bytes = Vec::new();
        while let Some(part) = response
            .chunk()
            .await
            .map_err(|_| anyhow::anyhow!("issue response interrupted"))?
        {
            ensure!(
                part.len() <= MAX_RESPONSE - bytes.len(),
                "issue response too large"
            );
            bytes.extend_from_slice(&part);
        }
        serde_json::from_slice(&bytes).context("unexpected GitHub response")
    }
}

#[async_trait::async_trait]
impl ReadIssues for Github<'_> {
    async fn repository(&self, remote: &str) -> Result<Value> {
        self.fetch(remote, None).await
    }
    async fn issues(&self, feed: &IssueFeed, page: u32) -> Result<Value> {
        self.fetch(&feed.remote, Some((feed, page))).await
    }
}

pub(super) async fn identify(api: &impl ReadIssues, remote: &str) -> Result<Id> {
    let repo = api.repository(remote).await?;
    let id = repo["id"].as_u64().context("missing repository identity")?;
    ensure!(
        id > 0
            && repo["full_name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(remote))
            && repo["private"] == false
            && repo["disabled"] == false
            && repo["archived"] == false
            && repo["has_issues"] == true,
        "select an active public GitHub repository with issues enabled"
    );
    Ok(id.to_string())
}

pub(super) struct Report {
    pub issue: Issue,
    pub title: String,
    pub body: String,
}

// Only a selected issue with the expected repository URL can produce a
// numbered hint. There is no field for a rejected title, body or author.
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub(super) enum Skipped {
    Unavailable,
    Unverified,
    Filtered,
    Duplicate,
    TooLong { number: u64 },
    InvalidText { number: u64 },
    Reserved { number: u64 },
}

pub(super) fn parse(feed: &IssueFeed, data: &Value, v: &View) -> Result<(Report, String), Skipped> {
    if data.get("pull_request").is_some() || data["state"] != "open" || data["locked"] != false {
        return Err(Skipped::Unavailable);
    }
    let issue = Issue {
        remote: feed.remote.clone(),
        repository_id: feed.repository_id.clone(),
        issue_id: data["id"].as_u64().ok_or(Skipped::Unverified)?.to_string(),
        number: data["number"].as_u64().ok_or(Skipped::Unverified)?,
        labelled: data["labels"]
            .as_array()
            .ok_or(Skipped::Unverified)?
            .iter()
            .any(|v| {
                v["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case("kithrail"))
            }),
        collaborator: matches!(
            data["author_association"].as_str(),
            Some("OWNER" | "MEMBER" | "COLLABORATOR")
        ),
    };
    let number = issue.number;
    let url = format!("https://github.com/{}/issues/{number}", feed.remote);
    if !data["html_url"]
        .as_str()
        .is_some_and(|link| link.eq_ignore_ascii_case(&url))
    {
        return Err(Skipped::Unverified);
    }
    if !issue.selected(feed) {
        return Err(Skipped::Filtered);
    }
    if v.known_issue(&issue) {
        return Err(Skipped::Duplicate);
    }
    let title = data["title"]
        .as_str()
        .ok_or(Skipped::Unverified)?
        .trim()
        .to_string();
    let body = match data.get("body").ok_or(Skipped::Unverified)? {
        Value::Null => String::new(),
        Value::String(s) => s.replace("\r\n", "\n").trim().to_owned(),
        _ => return Err(Skipped::Unverified),
    };
    let description = issue
        .checked_description(&title, &body)
        .map_err(|reason| match reason {
            IssueTextProblem::TooLong => Skipped::TooLong { number },
            IssueTextProblem::Invalid => Skipped::InvalidText { number },
            IssueTextProblem::Reserved => Skipped::Reserved { number },
        })?;
    Ok((Report { issue, title, body }, description))
}

pub(super) struct Page {
    pub scanned: usize,
    pub entries: Vec<Report>,
    pub skipped: Vec<Skipped>,
    pub next: u32,
}

pub(super) async fn page(
    api: &impl ReadIssues,
    feed: &IssueFeed,
    page: u32,
    v: &View,
) -> Result<Page> {
    let documents = api.issues(feed, page).await?;
    let items = documents.as_array().context("missing issue list")?;
    ensure!(items.len() <= PAGE_SIZE, "unexpected number of issues");
    let mut entries: Vec<Report> = Vec::new();
    // Preview and dispatch must agree on the first distinct reports, even
    // when two separate GitHub issues describe the same objective.
    let mut descriptions = std::collections::BTreeSet::new();
    let mut skipped = Vec::new();
    for item in items {
        let (report, description) = match parse(feed, item, v) {
            Ok(parsed) => parsed,
            Err(reason) => {
                skipped.push(reason);
                continue;
            }
        };
        if v.objectives
            .values()
            .any(|o| o.title.trim().eq_ignore_ascii_case(&description))
            || entries.iter().any(|other| {
                other.issue.issue_id == report.issue.issue_id
                    || other.issue.number == report.issue.number
            })
            || !descriptions.insert(description.to_ascii_lowercase())
        {
            skipped.push(Skipped::Duplicate);
        } else {
            entries.push(report);
        }
    }
    // Recheck by name after reading a page. A rename, archival, transfer or
    // replacement during this request must never enqueue the wrong project.
    ensure!(
        identify(api, &feed.remote).await? == feed.repository_id,
        "GitHub repository identity changed. Inspect the new source before enabling intake"
    );
    let next = if items.len() == PAGE_SIZE {
        page.checked_add(1).context("issue page limit exceeded")?
    } else {
        1
    };
    Ok(Page {
        scanned: items.len(),
        entries,
        skipped,
        next,
    })
}
