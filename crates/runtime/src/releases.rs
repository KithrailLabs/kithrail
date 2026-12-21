//! Explicit, read-only release discovery. This is independent of project
//! publishing and never opens a profile, publisher credential or update asset.
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, StatusCode};
use semver::Version;
use serde_json::{Value, json};
use std::{cmp::Ordering, time::Duration};

const REPOSITORY: &str = "KithrailLabs/kithrail";
const REPOSITORY_ID: u64 = 1_505_147_244;
const MAX_BODY: usize = 512 * 1024;

#[derive(Clone, Copy)]
enum Query {
    Repository,
    Latest,
}

fn request(client: &Client, query: Query) -> reqwest::RequestBuilder {
    let suffix = match query {
        Query::Repository => "",
        Query::Latest => "/releases/latest",
    };
    client
        .get(format!("https://api.github.com/repos/{REPOSITORY}{suffix}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2026-03-10")
        .header("User-Agent", "Kithrail-release-check")
}

async fn fetch(client: &Client, query: Query) -> Result<Option<Value>> {
    let mut reply = request(client, query)
        .send()
        .await
        .context("Cannot reach GitHub to check releases")?;
    match reply.status() {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND if matches!(query, Query::Latest) => return Ok(None),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            bail!("GitHub denied or rate-limited this check. Try again later.")
        }
        status => bail!(
            "GitHub returned HTTP {}. Release status is unknown.",
            status.as_u16()
        ),
    }
    let mut body = Vec::new();
    while let Some(part) = reply.chunk().await? {
        ensure!(
            part.len() <= MAX_BODY - body.len(),
            "Release information exceeds the size limit"
        );
        body.extend_from_slice(&part);
    }
    Ok(Some(
        serde_json::from_slice(&body).context("Unexpected GitHub response")?,
    ))
}

fn check_source(repo: &Value) -> Result<()> {
    ensure!(
        repo["id"] == REPOSITORY_ID
            && repo["full_name"] == REPOSITORY
            && repo["private"] == false
            && repo["archived"] == false
            && repo["disabled"] == false,
        "The public Kithrail repository identity or availability has changed"
    );
    Ok(())
}

fn compare(installed: &str, release: Option<&Value>) -> Result<Value> {
    let page = format!("https://github.com/{REPOSITORY}/releases");
    let Some(info) = release else {
        return Ok(
            json!({"installed":installed, "latest":null, "state":"unpublished", "page":page}),
        );
    };
    let tag = info["tag_name"].as_str().context("Missing release tag")?;
    let plain = tag.strip_prefix('v').unwrap_or(tag);
    let version = Version::parse(plain).context("Unexpected Kithrail version")?;
    ensure!(
        version.pre.is_empty()
            && version.build.is_empty()
            && info["draft"] == false
            && info["prerelease"] == false
            && info["published_at"].as_str().is_some_and(|s| !s.is_empty())
            && info["html_url"] == format!("{page}/tag/{tag}"),
        "GitHub did not return a published stable Kithrail version"
    );
    let state = match version.cmp(&Version::parse(installed)?) {
        Ordering::Greater => "available",
        Ordering::Less => "ahead",
        Ordering::Equal => "current",
    };
    // Never pass through release notes, assets or a server-supplied link.
    Ok(
        json!({"installed":installed,"latest":plain,"state":state,"page":format!("{page}/tag/{tag}")}),
    )
}

/// Called only by the local check-release command or the dashboard button.
/// A release notification grants no authority to replace the running app.
pub async fn check_release() -> Result<Value> {
    let client = Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .build()?;
    let repo = fetch(&client, Query::Repository)
        .await?
        .context("Repository unavailable")?;
    check_source(&repo)?;
    let release = fetch(&client, Query::Latest).await?;
    compare(env!("CARGO_PKG_VERSION"), release.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn published(tag: &str) -> Value {
        json!({"tag_name":tag,"draft":false,"prerelease":false,"published_at":"2026-10-01T16:00:00Z",
            "html_url":format!("https://github.com/{REPOSITORY}/releases/tag/{tag}"),
            "body":"ignored","assets":[{"url":"https://example.invalid/file"}]})
    }

    #[test]
    fn compare_only_published_stable_versions() -> Result<()> {
        let version = "0.1.8";
        assert_eq!(compare(version, None)?["state"], "unpublished");
        for (tag, expected) in [
            ("v0.1.10", "available"),
            ("0.1.8", "current"),
            ("v0.1.7", "ahead"),
        ] {
            let result = compare(version, Some(&published(tag)))?;
            assert_eq!(result["state"], expected);
            assert_eq!(result["latest"], tag.trim_start_matches('v'));
            assert_eq!(result.as_object().unwrap().len(), 4);
            assert_eq!(
                result["page"],
                format!("https://github.com/KithrailLabs/kithrail/releases/tag/{tag}")
            );
        }
        for tag in [
            "1.0",
            "v01.2.3",
            "v1.0.0-rc.1",
            "v1.0.0+metadata",
            "v1.0.0/path",
            "main",
        ] {
            assert!(compare(version, Some(&published(tag))).is_err());
        }
        for (k, v) in [
            ("draft", json!(true)),
            ("prerelease", json!(true)),
            ("published_at", Value::Null),
            (
                "html_url",
                json!("https://example.invalid/releases/tag/v1.2.3"),
            ),
        ] {
            let mut bad = published("v1.2.3");
            bad[k] = v;
            assert!(compare(version, Some(&bad)).is_err());
        }
        Ok(())
    }

    #[test]
    fn release_checks_have_no_caller_controlled_url_or_account() -> Result<()> {
        let repo = json!({"id":REPOSITORY_ID,"full_name":REPOSITORY,"private":false,"disabled":false,"archived":false});
        check_source(&repo)?;
        for k in ["id", "full_name", "private", "disabled", "archived"] {
            let mut other = repo.clone();
            other[k] = match k {
                "id" => json!(REPOSITORY_ID + 1),
                "full_name" => json!("owner/fork"),
                _ => json!(true),
            };
            assert!(check_source(&other).is_err());
        }
        assert!(
            serde_json::from_value::<crate::Control>(
                json!({"op":"check_release","url":"https://example.invalid"})
            )
            .is_err()
        );
        for query in [Query::Repository, Query::Latest] {
            let request = request(&Client::new(), query).build()?;
            assert_eq!(request.method(), reqwest::Method::GET);
            assert!(request.body().is_none());
            assert_eq!(request.url().host_str(), Some("api.github.com"));
            assert!(request.url().query().is_none());
            assert_eq!(request.headers().len(), 3);
            assert!(!request.headers().contains_key("authorization"));
            assert!(!request.headers().contains_key("cookie"));
        }
        Ok(())
    }
}
