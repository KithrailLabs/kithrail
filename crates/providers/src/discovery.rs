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
}
impl Endpoint {
    pub async fn discover(&self, account: &str) -> Result<Catalog> {
        ensure!(valid_name(account), "invalid account alias");
        let alias = format!("provider/{}/{account}", self.kind());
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
                    let (models, status) = codex::catalog(executable, home).await?;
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
                    let session = kithrail_claude_code::Personal::open(home, None, 256).await?;
                    (
                        session
                            .models()
                            .filter_map(|id| AvailableModel::new(id, false, 32768))
                            .collect(),
                        None,
                    )
                }
                Endpoint::Cursor { node, adapter } => {
                    (cursor::catalog(node, adapter, &alias).await?, None)
                }
            })
        })
        .await
        .context("provider catalog timed out")??;
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        ensure!(models.len() <= 1024, "provider catalog is too large");
        Ok(Catalog {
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
