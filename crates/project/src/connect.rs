//! Review current committed inputs for a known project layout. No checkout,
//! worktree scan, remote lookup, dependency download or build happens here.
use super::*;
use crate::adoption::head;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    KithrailChecks,
    KithrailRegression,
    KithrailScheduling,
    KithrailDevelopment,
    KithrailRuntime,
    GameExports,
    GamePilot,
}

impl Preset {
    /// Test harnesses consume only explicitly supplied pins. All access,
    /// commands and permissions still come from the built-in template.
    /// Production onboarding instead uses CheckoutRequest::preview.
    pub fn reviewed_pilot(self) -> Result<ProjectSpec> {
        let path = std::env::var_os("KITHRAIL_PILOT_SPEC").context(
            "Set KITHRAIL_PILOT_SPEC to a private game-pilot preview from connect-project",
        )?;
        let path = Path::new(&path);
        ensure!(
            path.is_file() && path.metadata()?.len() <= 1024 * 1024,
            "Expected a local preview under 1 MiB"
        );
        let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        self.with_pins(serde_json::from_value(
            value.get("spec").unwrap_or(&value).clone(),
        )?)
    }

    fn with_pins(self, review: ProjectSpec) -> Result<ProjectSpec> {
        ensure!(
            matches!(self, Self::GameExports | Self::GamePilot),
            "Expected a game template"
        );
        review.require_pinned()?;
        let mut reference = Self::GamePilot.spec()?;
        let mut spec = self.spec()?;
        ensure!(
            review.repos.len() == reference.repos.len(),
            "Supply a full game-pilot preview"
        );
        for (i, repo) in review.repos.iter().enumerate() {
            for project in [&mut reference, &mut spec] {
                project.repos[i].branch.clone_from(&repo.branch);
                project.repos[i].revision.clone_from(&repo.revision);
                if repo.name == "game.shared" {
                    project
                        .toolchains
                        .insert("studio".into(), repo.revision.clone());
                }
            }
        }
        reference.name.clone_from(&review.name);
        reference
            .allowed_model_licenses
            .clone_from(&review.allowed_model_licenses);
        ensure!(
            reference == review,
            "Use an unmodified, local-only game-pilot preview"
        );
        spec.require_pinned()?;
        Ok(spec)
    }

    pub fn spec(self) -> Result<ProjectSpec> {
        let spec: ProjectSpec = match self {
            Self::KithrailChecks => kithrail_template(false)?,
            Self::KithrailRegression => kithrail_template(true)?,
            Self::KithrailDevelopment => crate::self_project::development()?,
            Self::KithrailRuntime => crate::self_project::runtime()?,
            Self::KithrailScheduling => {
                let mut spec: ProjectSpec = serde_json::from_str(include_str!(
                    "../../../examples/kithrail-scheduler.json"
                ))?;
                let [repo] = spec.repos.as_mut_slice() else {
                    anyhow::bail!("Invalid scheduler layout")
                };
                spec.name = "Kithrail scheduling".into();
                spec.vision="Improve how Kithrail assigns work. Preserve resource, priority and review safeguards. Propose changes to queue selection or scheduling tests. Run the core and scheduler suites together. The installed application changes only through a separate tested upgrade.".into();
                repo.writable = vec![
                    "crates/scheduler/src/priority.rs".into(),
                    "crates/scheduler/src/focus.rs".into(),
                    "crates/scheduler/tests".into(),
                ];
                spec.protected_paths
                    .retain(|path| path != "kithrail/crates/scheduler/src");
                spec.protected_paths.extend([
                    "kithrail/crates/scheduler/src/lib.rs".into(),
                    "kithrail/crates/scheduler/src/tests".into(),
                ]);
                spec
            }
            Self::GameExports => {
                serde_json::from_str(include_str!("../../../examples/game-exports.json"))?
            }
            Self::GamePilot => {
                serde_json::from_str(include_str!("../../../examples/game-pilot.json"))?
            }
        };
        spec.check()?;
        ensure!(
            !spec.publish
                && spec.allowed_providers == ["local".into()].into()
                && !spec.checks.is_empty(),
            "Local templates require checks, local providers and proposal mode"
        );
        Ok(spec)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckoutRequest {
    pub preset: Preset,
    pub roots: Roots,
    pub name: Option<String>,
    pub allowed_model_licenses: Option<ModelLicenses>,
    /// Context sharing is separate from a device grant and an account budget.
    #[serde(default)]
    pub hosted_providers: BTreeSet<String>,
}

#[derive(Debug, Serialize)]
pub struct InputSummary {
    pub name: String,
    pub files: usize,
    pub writable: usize,
    pub bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct CheckoutPreview {
    pub spec: ProjectSpec,
    pub expected: Id,
    pub inputs: Vec<InputSummary>,
    pub files: usize,
    pub bytes: u64,
    // Local bindings never enter the shared specification or response.
    #[serde(skip)]
    pub roots: Roots,
}

fn has_path(files: &Map<File>, key: &str) -> bool {
    let prefix = format!("{key}/");
    files.contains_key(key)
        || files
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(k, _)| k.starts_with(&prefix))
}

impl CheckoutRequest {
    pub async fn preview(self) -> Result<CheckoutPreview> {
        let mut spec = self.preset.spec()?;
        if let Some(name) = self.name {
            ensure!(
                !name.chars().any(char::is_control),
                "Choose a one-line project name"
            );
            spec.name = name.trim().to_owned();
        }
        spec.allowed_model_licenses = self.allowed_model_licenses;
        for provider in self.hosted_providers {
            ensure!(
                matches!(provider.as_str(), "codex" | "claude" | "cursor"),
                "Choose Codex, Claude or Cursor for hosted project access"
            );
            spec.allowed_providers.insert(provider);
        }
        ensure!(
            self.roots.len() == spec.repos.len(),
            "Select a separate checkout for every repository"
        );
        let mut roots = Roots::new();
        for repo in &mut spec.repos {
            let path = self
                .roots
                .get(&repo.name)
                .with_context(|| format!("Select the {} checkout", repo.name))?;
            ensure!(
                path.is_absolute() && path.is_dir() && !path.is_symlink(),
                "Choose the actual {} checkout folder",
                repo.name
            );
            let root = path.canonicalize()?;
            ensure!(
                !roots.values().any(|p| p == &root),
                "Select a different checkout for each repository"
            );
            let checkout = inspect(&root).await.with_context(|| {
                format!(
                    "Choose a Git checkout with a local commit for {}",
                    repo.name
                )
            })?;
            repo.branch = checkout.branch;
            repo.revision = checkout.revision;
            // Do not copy a user-provided remote URL, private owner or local
            // directory name into the project. Keep the template's labels.
            if repo.name == "game.shared" {
                spec.toolchains
                    .insert("studio".into(), repo.revision.clone());
            }
            roots.insert(repo.name.clone(), root);
        }
        spec.require_pinned()?;
        // Local Git views hold only object metadata. The same 1 TiB index
        // bound applies when the runtime later reads it. Actual snapshots
        // and VM transfers are charged to their respective owner limits.
        let tree = Tree::open(&spec, &roots, 1 << 40).await?;
        let mut inputs = Vec::new();
        for repo in &spec.repos {
            for input in &repo.inputs {
                if matches!(self.preset, Preset::KithrailRegression)
                    && repo.writable.contains(input)
                {
                    ensure!(
                        !has_path(&tree.files, &format!("{}/{input}", repo.name)),
                        "This checkout already contains the regression test. Choose another objective."
                    );
                    continue;
                }
                ensure!(
                    has_path(&tree.files, &format!("{}/{input}", repo.name)),
                    "{} is missing the committed input {input}. Check the folder and template.",
                    repo.name
                );
            }
            let mut summary = InputSummary {
                name: repo.name.clone(),
                files: 0,
                writable: 0,
                bytes: 0,
            };
            for f in tree.files.values().filter(|f| f.repo == repo.name) {
                summary.files += 1;
                summary.writable += usize::from(editable(&spec, repo, &f.path));
                summary.bytes += f.size;
            }
            inputs.push(summary);
        }
        for path in spec.dependencies.iter().chain(&spec.skills) {
            ensure!(
                tree.files.contains_key(path),
                "The selected revisions lack the required file {path}"
            );
        }
        for path in &spec.protected_paths {
            ensure!(
                has_path(&tree.files, path),
                "Missing protected path {path}. Review the template for this revision."
            );
        }
        if matches!(self.preset, Preset::KithrailRegression) {
            // Only offer this deliberately incomplete exercise against the
            // two public source fixtures it was designed and tested for.
            for (path, bytes) in [
                (
                    "kithrail/crates/providers/src/threads.rs",
                    include_bytes!("../../providers/src/threads.rs").as_slice(),
                ),
                (
                    "kithrail/scripts/check_threads.rs",
                    include_bytes!("../../../scripts/check_threads.rs").as_slice(),
                ),
            ] {
                ensure!(
                    tree.files
                        .get(path)
                        .is_some_and(|f| f.oid == blob_hash(bytes)),
                    "The protected regression exercise changed. Choose another objective."
                );
            }
        }
        if matches!(
            self.preset,
            Preset::KithrailScheduling | Preset::KithrailDevelopment | Preset::KithrailRuntime
        ) {
            ensure!(
                tree.files
                    .contains_key("kithrail/crates/scheduler/src/priority.rs"),
                "Select a Kithrail revision with the priority scheduler"
            );
        }
        for r in &spec.repos {
            ensure!(
                head(&roots[&r.name], r)
                    .await
                    .with_context(|| format!("Select a named local branch in {}", r.name))?
                    == r.revision,
                "{} moved during inspection. Preview the checkouts again.",
                r.name
            );
        }
        let expected = digest(&(
            "kithrail/checkout-preview/v1",
            self.preset,
            &roots,
            tree.fingerprint(),
        ));
        Ok(CheckoutPreview {
            spec,
            expected,
            inputs,
            files: tree.files.len(),
            bytes: tree.total,
            roots,
        })
    }
}

impl CheckoutPreview {
    pub fn confirm(&self, expected: &str) -> Result<()> {
        ensure!(
            self.expected == expected,
            "The selected folders, commits or project access changed. Review the checkouts again."
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_pins_cannot_change_checks_or_grant_provider_access() -> Result<()> {
        let mut review = Preset::GamePilot.spec()?;
        assert!(review.require_pinned().is_err());
        assert!(Preset::GameExports.with_pins(review.clone()).is_err());
        review.repos[0].revision = "1".repeat(40);
        review.repos[1].revision = "2".repeat(40);
        assert!(Preset::GamePilot.with_pins(review.clone()).is_err());
        review.toolchains.insert("studio".into(), "1".repeat(40));
        let comparison = Preset::GameExports.with_pins(review.clone())?;
        assert_eq!(comparison.revisions(), review.revisions());
        assert!(comparison.repos.iter().all(|r| r.writable.is_empty()));
        assert_eq!(Preset::GamePilot.with_pins(review.clone())?, review);
        review.allowed_providers.insert("cursor".into());
        assert!(Preset::GamePilot.with_pins(review.clone()).is_err());
        review.allowed_providers.remove("cursor");
        review.checks[0].argv.push("extra".into());
        assert!(Preset::GamePilot.with_pins(review).is_err());
        Ok(())
    }
}
