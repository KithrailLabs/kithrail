use super::*;
use kithrail_core::{Map, ModelLicense};

#[derive(clap::Args)]
pub(super) struct Connect {
    #[arg(value_parser = ["kithrail-checks", "kithrail-regression", "kithrail-scheduling", "kithrail-development", "kithrail-runtime","game-exports", "game-pilot"])]
    preset: String,
    /// Repeat NAME=PATH for each required checkout, e.g. kithrail=/path/to/repo.
    #[arg(long, value_name = "NAME=PATH", required = true)]
    checkout: Vec<String>,
    /// Optional project name visible to its members.
    #[arg(long)]
    name: Option<String>,
    /// Limit local weights by license. Repeat for each permitted SPDX ID.
    #[arg(long, conflicts_with = "deny_all")]
    allow: Vec<String>,
    /// Permit project context for this service. Repeat per service. No account is connected.
    #[arg(long = "provider", value_parser = ["codex", "claude", "cursor"])]
    hosted_providers: Vec<String>,
    /// Deny local weights for this project.
    #[arg(long)]
    deny_all: bool,
    /// Omit to preview. Pass the exact preview fingerprint to create a project.
    #[arg(long)]
    expected: Option<String>,
}

impl Connect {
    pub(super) fn request(self) -> Result<Value> {
        let mut roots = Map::new();
        for value in self.checkout {
            let (id, path) = value.split_once('=').context("Use --checkout NAME=PATH")?;
            ensure!(
                valid_name(id) && !path.is_empty(),
                "Use --checkout NAME=PATH"
            );
            ensure!(
                roots
                    .insert(id.to_owned(), absolute(Path::new(path))?)
                    .is_none(),
                "Specify each checkout once"
            );
        }
        let licenses = if self.allow.is_empty() && !self.deny_all {
            None
        } else {
            Some(
                self.allow
                    .iter()
                    .map(|s| ModelLicense::parse(s))
                    .collect::<Result<Vec<_>>>()?,
            )
        };
        let input = json!({"preset":self.preset.replace('-',"_"),"roots":roots,"name":self.name,"allowed_model_licenses":licenses,"hosted_providers":self.hosted_providers});
        Ok(match self.expected {
            Some(expected) => json!({"op":"connect_checkouts","input":input,"expected":expected}),
            None => json!({"op":"preview_checkouts","input":input}),
        })
    }
}
