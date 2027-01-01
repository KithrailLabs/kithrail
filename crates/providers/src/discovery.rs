//! Read-only capability discovery. No task, project details or transcript
//! are included in provider catalog requests.
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AvailableModel {
    pub id: String,
    pub images: bool,
    pub context: u32,
}
impl AvailableModel {
    pub(crate) fn new(id: &str, images: bool, context: u64) -> Option<Self> {
        if id.is_empty()
            || id.len() > 160
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
        {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            images,
            context: context.clamp(1024, 2_000_000) as u32,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    pub provider: String,
    pub models: Vec<AvailableModel>,
    pub limits: Option<CodexStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<CursorAccount>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CursorAccount {
    /// A user key has a stable owner. This does not establish plan coverage.
    pub personal: bool,
    /// Only a key created by this node's browser flow has a known expiry.
    pub expires_at: Option<u64>,
    /// Local, keyed commitment for the setup preview, never a public ID.
    #[serde(skip)]
    pub binding: Option<Id>,
}
impl Endpoint {
    pub async fn discover(&self, account: &str) -> Result<Catalog> {
        self.discover_checked(account, None).await
    }
    pub async fn discover_checked(
        &self,
        account: &str,
        login: Option<&LoginCheck>,
    ) -> Result<Catalog> {
        self.discover_observed(account, login, None).await
    }
    /// Inspect a catalog without sending a prompt. The caller decides which
    /// owner-local scope may retain incidental CLI quota observations.
    pub async fn discover_observed(
        &self,
        account: &str,
        login: Option<&LoginCheck>,
        observer: Option<Stream>,
    ) -> Result<Catalog> {
        #[cfg(not(unix))]
        let _ = observer;
        ensure!(valid_name(account), "invalid account alias");
        let alias = format!("provider/{}/{account}", self.kind());
        let mut cursor_account = None;
        let (mut models, limits) = timeout(Duration::from_secs(45), async {
            Ok::<_, anyhow::Error>(match self {
                Endpoint::Local { worker } => {
                    let m = worker.model_spec()?;
                    m.verify(&worker.weights).await?;
                    (
                        vec![AvailableModel {
                            id: m.name,
                            images: false,
                            context: m.context,
                        }],
                        None,
                    )
                }
                Endpoint::Codex { executable, home } => {
                    let (models, status) = codex::catalog(executable, home, login).await?;
                    (models, Some(status))
                }
                Endpoint::Claude => {
                    ensure!(
                        account != CLAUDE_PERSONAL,
                        "use the subscription connection"
                    );
                    (claude::catalog(&alias).await?, None)
                }
                #[cfg(windows)]
                Endpoint::ClaudeCode { .. } => {
                    anyhow::bail!("Connect Claude Code on a macOS or Linux execution peer")
                }
                #[cfg(unix)]
                Endpoint::ClaudeCode { home } => {
                    ensure!(account == CLAUDE_PERSONAL, "wrong Claude Code account");
                    let callback = observer.map(|stream| {
                        Box::new(move |signal, _| {
                            stream(Update::ClaudeWindow { signal });
                            Ok(())
                        }) as kithrail_claude_code::RateObserver
                    });
                    let session = kithrail_claude_code::Personal::open_observed(
                        home,
                        None,
                        256,
                        login.map(|check| check.as_ref()),
                        callback,
                    )
                    .await?;
                    (
                        session
                            .models()
                            .filter_map(|id| AvailableModel::new(id, false, 32768))
                            .collect(),
                        None,
                    )
                }
                Endpoint::Cursor { node, adapter } => {
                    let (models, metadata) = cursor::catalog(node, adapter, &alias, login).await?;
                    cursor_account = Some(metadata);
                    (models, None)
                }
            })
        })
        .await
        .context("provider catalog timed out")??;
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        ensure!(models.len() <= 1024, "provider catalog is too large");
        Ok(Catalog {
            cursor: cursor_account,
            provider: self.kind().into(),
            models,
            limits,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn untrusted_model_names_are_not_prompt_instructions() {
        assert!(
            AvailableModel::new("family/model-v1.3", true, u64::MAX)
                .is_some_and(|m| m.context == 2_000_000)
        );
        for invalid in ["", "a tag", "../name\n", "tool;run", "<test>", "foo?bar=11"] {
            assert!(AvailableModel::new(invalid, false, 16384).is_none());
        }
    }
}
