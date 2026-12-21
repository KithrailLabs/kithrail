//! Read just enough metadata from a checkout for an explicit, local import.
//! Never return a raw remote URL. It may contain a password or an access token.
use super::*;
use std::time::Duration;
use tokio::io::AsyncReadExt;

#[derive(Serialize, Debug, Clone)]
pub struct Checkout {
    pub name: String,
    pub remote: String,
    pub revision: String,
    pub branch: String,
    pub entries: Vec<String>,
    pub omitted: bool,
}

pub(super) async fn read_git(root: &Path, args: &[&str], bound: u64) -> Result<Option<Vec<u8>>> {
    tokio::time::timeout(Duration::from_secs(12), async {
        let mut git = super::git::git(root)?;
        let mut proc = git.args(args).spawn().context("Git is unavailable")?;
        let mut out = Vec::new();
        proc.stdout
            .take()
            .context("Git output missing")?
            .take(bound + 1)
            .read_to_end(&mut out)
            .await?;
        ensure!(
            out.len() as u64 <= bound,
            "Git metadata exceeds the import limit"
        );
        Ok(if proc.wait().await?.success() {
            Some(out)
        } else {
            None
        })
    })
    .await
    .context("Git inspection timed out")?
}
async fn line(root: &Path, args: &[&str]) -> Result<Option<String>> {
    Ok(read_git(root, args, 4096)
        .await?
        .and_then(|data| String::from_utf8(data).ok())
        .map(|s| s.trim().to_string()))
}
fn safe_remote(url: &str) -> Option<String> {
    let path = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|p| url.strip_prefix(p))?;
    let remote = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repo) = remote.split_once('/')?;
    (valid_name(owner) && valid_name(repo)).then(|| remote.to_owned())
}

pub async fn inspect(root: &Path) -> Result<Checkout> {
    let revision = line(root, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await?
        .filter(|s| git_hash(s))
        .context("Choose a Git checkout with at least one committed revision")?;
    let branch = line(root, &["symbolic-ref", "--short", "--quiet", "HEAD"])
        .await?
        .filter(|s| branch_name(s))
        .unwrap_or_else(|| "detached".to_string());
    let remote = line(
        root,
        &[
            "config",
            "--no-includes",
            "--local",
            "--get",
            "remote.origin.url",
        ],
    )
    .await?
    .and_then(|s| safe_remote(&s));
    let name = remote
        .as_deref()
        .and_then(|r| r.split_once('/'))
        .map(|(_, name)| name)
        .or_else(|| root.file_name().and_then(|s| s.to_str()))
        .filter(|s| valid_name(s) && !s.starts_with('.'))
        .unwrap_or("workspace")
        .to_owned();
    let raw = read_git(root, &["ls-tree", "-z", &revision], 2 * 1024 * 1024)
        .await?
        .context("Cannot read the current Git tree")?;
    let mut entries = vec![];
    let mut omitted = false;
    for item in raw.split(|b| *b == 0) {
        let Some((metadata, path)) = std::str::from_utf8(item)
            .ok()
            .and_then(|s| s.split_once('\t'))
        else {
            continue;
        };
        let kind = metadata.split_ascii_whitespace().next();
        if !matches!(kind, Some("100644" | "100755" | "040000"))
            || !relative(path)
            || sensitive(path)
        {
            continue;
        }
        if entries.len() == 128 {
            omitted = true;
            break;
        }
        let suffix = if kind == Some("040000") { "/" } else { "" };
        entries.push(format!("{path}{suffix}"));
    }
    Ok(Checkout {
        name: name.clone(),
        remote: remote.unwrap_or_else(|| format!("local/{name}")),
        branch,
        revision,
        entries,
        omitted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_inspection_never_returns_credentials() {
        assert_eq!(
            safe_remote("git@github.com:unit/private.git").as_deref(),
            Some("unit/private")
        );
        assert_eq!(
            safe_remote("https://github.com/unit/private").as_deref(),
            Some("unit/private")
        );
        for url in [
            "https://u:key@github.com/unit/private.git",
            "https://github.com/unit/private?token=x",
            "ssh://other/secret",
            "/other/checkout",
        ] {
            assert!(safe_remote(url).is_none());
        }
    }
}
