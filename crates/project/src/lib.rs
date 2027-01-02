//! Immutable source views. Git plumbing reads pinned blobs only. Neither
//! checkouts, repository scripts, nor configured filters run on the host.
use anyhow::{Context, Result, ensure};
use kithrail_core::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
mod cargo;
mod git;
pub use cargo::{CargoPlan, Package};
mod adoption;
mod revisions;
pub use revisions::{HeadChange, InputChange, RevisionPage, RevisionPreview, compare_revisions};
mod access;
mod connect;
pub use connect::{CheckoutPreview, CheckoutRequest, InputSummary, Preset};
mod import;
pub use access::*;
pub use git::*;
pub use import::*;
mod draft;
pub use draft::*;
mod patch;
pub use patch::PatchCapacity;
mod symbols;
pub use symbols::{Coverage, Symbol, SymbolIndex};
mod window;
pub use window::{EditWindow, MAX_NAMED_SOURCE};
mod targets;
pub use targets::mentions_file;
mod context;
pub use context::*;
mod bundle;
mod example;
mod self_project;
pub use bundle::*;
pub use example::{
    SAMPLE_TITLE, example, example_basis, example_bundle, example_bundle_for, team_example,
};
pub use self_project::{kithrail_template, suggested_objective, text_only_workspace_check};

pub const MAX_BODY: usize = 16 * 1024 * 1024;
pub const MAX_FILE: u64 = 128 * 1024 * 1024;
pub type Roots = Map<PathBuf>;

pub fn within(path: &str, rules: &[String]) -> bool {
    relative(path)
        && rules.iter().any(|rule| {
            path == rule
                || path
                    .strip_prefix(rule)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
}
pub fn sensitive(path: &str) -> bool {
    path.to_lowercase().split('/').any(|p| {
        matches!(
            p,
            ".env"
                | ".npmrc"
                | ".pypirc"
                | ".ssh"
                | ".aws"
                | ".gnupg"
                | ".kube"
                | ".docker"
                | ".ds_store"
                | ".netrc"
                | ".git-credentials"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
                | "id_dsa"
                | "id_ed25519_sk"
                | "id_ecdsa_sk"
                | "auth.json"
                | "credentials.json"
                | "credentials.toml"
                | "credentials"
                | "secrets"
                | "secrets.json"
                | "secrets.toml"
                | ".kithrail"
                | "claude-code-login"
                | ".claude.json"
                | "organization.sqlite"
                | "game-preview.json"
        ) || p.starts_with(".env.")
            || p.starts_with(".kithrail-")
            || p.starts_with(".claude.json.backup")
            || p.starts_with("organization.sqlite-")
            || [
                ".key",
                ".pem",
                ".p12",
                ".pfx",
                ".jks",
                ".kdbx",
                ".keystore",
                ".keychain",
                ".keychain-db",
                ".mobileprovision",
                ".kithrail-db",
                ".recovery",
                ".recovery-key",
                ".secrets",
                ".private.json",
                ".private.toml",
                ".local.json",
                "-credentials.json",
                "_credentials.json",
                ".credentials.json",
            ]
            .iter()
            .any(|ext| p.ends_with(ext))
    })
}
pub fn allowed(repo: &Repository, path: &str) -> bool {
    !sensitive(path) && within(path, &repo.inputs) && !within(path, &repo.excluded)
}
pub fn protected(spec: &ProjectSpec, repository: &str, path: &str) -> bool {
    !spec.protected_paths.is_empty()
        && (within(path, &spec.protected_paths)
            || within(&format!("{repository}/{path}"), &spec.protected_paths))
}

pub fn editable(spec: &ProjectSpec, repo: &Repository, path: &str) -> bool {
    let lower = path.to_lowercase();
    allowed(repo, path)
        && within(path, &repo.writable)
        && !within(path, &repo.generated)
        && path.len() + repo.name.len() < 1024
        && !protected(spec, &repo.name, path)
        && !lower.split('/').any(|p| {
            matches!(
                p,
                ".github"
                    | ".gitattributes"
                    | ".gitmodules"
                    | ".gitconfig"
                    | ".gitlab-ci.yml"
                    | "agents.md"
                    | "claude.md"
                    | "codeowners"
                    | ".cursor"
                    | ".codex"
                    | ".claude"
            )
        })
}

/// Opt in to one exact GLB destination plus a writable sibling recipe.
/// Broad source rights alone never authorize generated binaries.
pub fn prop_target(spec: &ProjectSpec, repo: &Repository, path: &str) -> Option<String> {
    use kithrail_protocol::prop::{ASSET, SOURCE, TOOL};
    let (dir, filename) = path.rsplit_once('/')?;
    let output = format!("{dir}/{ASSET}");
    (filename == SOURCE
        && spec.tools.iter().any(|t| t == TOOL)
        && editable(spec, repo, path)
        && repo.generated.contains(&output)
        && allowed(repo, &output)
        && !protected(spec, &repo.name, &output))
    .then_some(output)
}

/// Model responses cannot supply executable mode bits, Git identities or base revisions.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub repo: String,
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub remove: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub summary: String,
    pub edits: Vec<Edit>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub repo: String,
    pub path: String,
    pub before: Option<Id>,
    pub executable: bool,
    /// Raw file content in canonical base64, or None to remove.
    pub data: Option<String>,
    pub producer: Option<String>,
}
impl Change {
    pub fn bytes(&self) -> Result<Option<Vec<u8>>> {
        self.data
            .as_deref()
            .map(kithrail_protocol::unb64)
            .transpose()
    }
    pub fn destination(&self) -> String {
        format!("{}/{}", self.repo, self.path)
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ChangeSet {
    pub version: u16,
    pub task: Id,
    pub spec: Id,
    pub bases: Map<Id>,
    pub summary: String,
    pub changes: Vec<Change>,
}
impl ChangeSet {
    pub fn create(source: &Tree, task: &str, plan: Proposal) -> Result<Self> {
        let mut out = Self {
            version: 1,
            task: task.into(),
            spec: digest(&source.spec),
            bases: source.spec.revisions(),
            summary: plan.summary,
            changes: vec![],
        };
        for edit in plan.edits {
            ensure!(
                !edit.content.contains('\0') && (!edit.remove || edit.content.is_empty()),
                "expected text edit or empty deletion"
            );
            let file = source.files.get(&format!("{}/{}", edit.repo, edit.path));
            let value = Change {
                repo: edit.repo,
                path: edit.path,
                before: file.map(|f| f.oid.clone()),
                executable: file.is_some_and(|f| f.executable),
                data: (!edit.remove).then(|| kithrail_protocol::b64(edit.content.as_bytes())),
                producer: None,
            };
            out.changes.push(value);
        }
        out.validate(&source.spec, task)?;
        out.compare(source)?;
        Ok(out)
    }
    pub fn repositories(&self) -> BTreeSet<Id> {
        self.changes.iter().map(|c| c.repo.clone()).collect()
    }
    pub fn validate(&self, spec: &ProjectSpec, task: &str) -> Result<()> {
        ensure!(
            self.version == 1
                && self.task == task
                && self.spec == digest(spec)
                && self.bases == spec.revisions(),
            "stale change set"
        );
        ensure!(
            kithrail_core::substantive(&self.summary)
                && self.summary.len() <= 8192
                && self.changes.len() <= 4096
                && (spec.repos.is_empty() || !self.changes.is_empty()),
            "empty or excessive changes"
        );
        let mut names = BTreeSet::new();
        let mut bytes = 0;
        for change in &self.changes {
            let repo = spec
                .repos
                .iter()
                .find(|r| r.name == change.repo)
                .context("unexpected target repository")?;
            ensure!(
                names.insert(change.destination().to_lowercase()),
                "ambiguous or duplicate path"
            );
            ensure!(
                change.destination().len() <= 1024 && change.before.as_deref().is_none_or(git_hash),
                "invalid Git metadata"
            );
            use kithrail_protocol::prop;
            let approved = if change.producer.as_deref() == Some(prop::TOOL) {
                change.data.is_some()
                    && !change.executable
                    && self.changes.iter().any(|c| {
                        c.repo == change.repo
                            && c.producer.is_none()
                            && c.data.is_some()
                            && prop_target(spec, repo, &c.path).as_ref() == Some(&change.path)
                    })
            } else if let Some(tool) = &change.producer {
                matches!(tool.as_str(), "export_assets" | "export_shared_code")
                    && spec.tools.contains(tool)
                    && repo.name == "game.godot"
                    && spec.toolchains.contains_key("studio")
                    && ["plan_export", "validate_export"]
                        .iter()
                        .all(|name| spec.tools.iter().any(|x| x == name))
                    && self.changes.iter().any(|f| {
                        f.producer.is_none()
                            && f.repo == "game.shared"
                            && f.path.starts_with("src/")
                    })
                    && (change.path == "shared-export.json"
                        || change.path.starts_with("rust/shared/")
                        || change.path.starts_with("assets/shared/"))
                    && allowed(repo, &change.path)
                    && within(&change.path, &repo.generated)
                    && !change.executable
                    && change.data.is_some()
                    && !protected(spec, &repo.name, &change.path)
            } else {
                editable(spec, repo, &change.path)
            };
            ensure!(approved, "path outside approved change scope");
            let recipe = change.producer.is_none()
                && change.path.rsplit('/').next() == Some(prop::SOURCE)
                && spec.tools.iter().any(|t| t == prop::TOOL);
            if recipe {
                ensure!(
                    change.data.is_some()
                        && !change.executable
                        && prop_target(spec, repo, &change.path).is_some(),
                    "a prop requires a writable source and an explicitly generated sibling asset.glb"
                );
            }
            if let Some(data) = change.bytes()? {
                if recipe {
                    prop::Prop::parse(&data)?;
                }
                bytes += data.len();
                ensure!(
                    bytes <= MAX_BODY && change.before.as_deref() != Some(&blob_hash(&data)),
                    "oversized or unchanged file"
                );
                if change.producer.is_none() {
                    ensure!(
                        std::str::from_utf8(&data).is_ok() && !data.contains(&0),
                        "binary edits need an approved asset tool"
                    );
                }
            } else {
                ensure!(change.before.is_some(), "deleting missing file");
            }
        }
        for key in &names {
            for (idx, _) in key.match_indices('/') {
                ensure!(
                    !names.contains(&key[..idx]),
                    "a file conflicts with a changed directory"
                );
            }
        }
        Ok(())
    }
    pub fn compare(&self, tree: &Tree) -> Result<()> {
        for c in &self.changes {
            let original = tree.files.get(&c.destination());
            ensure!(
                original.map(|f| &f.oid) == c.before.as_ref()
                    && original.is_some_and(|f| f.executable) == c.executable,
                "wrong file basis or mode"
            );
            if original.is_none() {
                ensure!(
                    !tree
                        .files
                        .keys()
                        .any(|name| name.eq_ignore_ascii_case(&c.destination())
                            || name.starts_with(&(c.destination() + "/"))
                            || c.destination().starts_with(&format!("{name}/"))),
                    "ambiguous file or directory"
                );
            }
        }
        Ok(())
    }
    pub fn overview(&self, max: usize) -> String {
        let mut out = self.summary.clone();
        for c in &self.changes {
            out.push_str(&format!(
                "\n{} {}",
                if c.data.is_none() { "Delete" } else { "Write" },
                c.destination()
            ));
            if let Ok(Some(data)) = c.bytes() {
                if let Some(tool) = &c.producer {
                    out.push_str(&format!(
                        " (reproduced by {tool}, {} bytes, BLAKE3 {})",
                        data.len(),
                        blake3::hash(&data)
                    ));
                } else if let Ok(body) = std::str::from_utf8(&data) {
                    out.push('\n');
                    out.push_str(body)
                }
            }
            if out.len() > max {
                break;
            }
        }
        truncate(&mut out, max);
        out
    }
}
pub fn truncate(s: &mut String, limit: usize) {
    if s.len() > limit {
        s.truncate(s.floor_char_boundary(limit))
    }
}
