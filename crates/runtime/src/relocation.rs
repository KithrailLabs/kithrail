//! A packaged node stores absolute paths. Launching a copy from elsewhere
//! must not run helpers from an older package with the current daemon.
use super::*;
use crate::doctor::PackagePaths;
use std::path::Path;

#[derive(Serialize)]
pub(super) struct Move {
    id: Id,
    from: PathBuf,
    to: PathBuf,
    models: Vec<Id>,
}

fn package_root(bin: &Path) -> Option<&Path> {
    if cfg!(target_os = "macos") {
        bin.ends_with("Contents/MacOS")
            .then_some(bin.parent()?.parent()?)
    } else {
        bin.ends_with("bin").then_some(bin.parent()?)
    }
}

fn resources(root: &Path) -> PathBuf {
    root.join(if cfg!(target_os = "macos") {
        "Contents/Resources/kithrail"
    } else {
        "share/kithrail"
    })
}

impl Settings {
    /// Recognize only a standard package. Custom host-managed paths retain
    /// their explicit meaning. Never probe or execute the old installation.
    fn old_package(&self, bin: &Path) -> Option<&Path> {
        let vm = self.vm.as_ref()?;
        let old_bin = vm.helper.parent()?;
        let from = package_root(old_bin)?;
        if old_bin == bin || !vm.helper.ends_with("kithrail-vm") || vm.diagnostics {
            return None;
        }
        if cfg!(target_os = "macos") && vm.image != resources(from).join("image") {
            return None;
        }
        if cfg!(target_os = "linux") && vm.image != Path::new("/var/lib/kithrail/image") {
            return None;
        }
        Some(from)
    }

    pub(super) fn relocation(&self) -> Result<Option<Move>> {
        let exe = std::env::current_exe()?;
        let bin = exe.parent().context("missing daemon directory")?;
        Ok(self.move_to(bin))
    }

    fn move_to(&self, bin: &Path) -> Option<Move> {
        let from = self.old_package(bin)?.to_owned();
        let to = package_root(bin)?.to_owned();
        let models = self
            .bindings
            .values()
            .filter_map(|b| match &b.endpoint {
                Endpoint::Local { worker }
                    if worker.executable.starts_with(&from)
                        || worker.weights.starts_with(&from) =>
                {
                    Some(worker.model.clone())
                }
                _ => None,
            })
            .collect();
        Some(Move {
            id: digest(&("package-move/1", self, &to)),
            from,
            to,
            models,
        })
    }

    pub(super) fn require_current_installation(&self) -> Result<()> {
        ensure!(
            self.relocation()?.is_none(),
            "this profile uses another installation. Review the installation change first"
        );
        Ok(())
    }
}

impl Runtime {
    pub(super) async fn relocate(
        self: &Arc<Self>,
        expected: Option<&str>,
        match_local: Option<(Id, Id)>,
    ) -> Result<Value> {
        let (mut settings, token) = {
            let state = self.state.lock();
            if expected.is_some() {
                ensure!(
                    !state.settings.contribution.enabled
                        && state.installation.is_none()
                        && state.jobs.is_empty(),
                    "stop local work and finish installation checks first"
                );
            }
            (state.settings.clone(), state.configuration.child_token())
        };
        let proposal = settings.relocation()?;
        let Some(expected) = expected else {
            return Ok(json!({"change":proposal}));
        };
        let change = proposal.context("installation paths are already current")?;
        ensure!(
            expected == change.id,
            "settings changed. Inspect the installation again"
        );
        let paths = PackagePaths::current(&self.home)?;
        let previous = settings.vm.as_ref().context("no guest configured")?;
        let old_bin = previous
            .helper
            .parent()
            .context("missing previous package directory")?;
        let mut updated = self.bundled_vm(&previous.limits)?;
        updated.scratch = previous.scratch.clone();
        ensure!(
            doctor::executable(&updated.helper),
            "install the packaged VM helper first"
        );
        for binding in settings.bindings.values_mut() {
            let Endpoint::Local { worker } = &mut binding.endpoint else {
                continue;
            };
            if !worker.executable.starts_with(&change.from)
                && !worker.weights.starts_with(&change.from)
            {
                continue;
            }
            let model = worker.model_spec()?;
            ensure!(
                worker.executable == old_bin.join("kithrail-model"),
                "custom model workers require a manual configuration update"
            );
            worker.executable = updated.helper.with_file_name("kithrail-model");
            ensure!(
                doctor::executable(&worker.executable),
                "install the packaged model worker first"
            );
            ensure!(
                !worker.gpu || paths.backend() != "cpu",
                "this package lacks the selected accelerator"
            );
            if worker.weights.starts_with(&change.from) {
                ensure!(
                    worker.weights == resources(&change.from).join("models").join(&model.file),
                    "custom weights require a manual configuration update"
                );
                worker.weights = self.model_storage(&model)?;
            }
            tokio::select! {
                _=token.cancelled()=>bail!("node settings changed during verification"),
                checked=model.verify(&worker.weights)=>checked.with_context(||format!("verify or provision {} before updating",model.name))?,
            }
        }
        settings.vm = Some(updated);
        settings.require_current_installation()?;
        if let Some((project, approved_spec)) = match_local {
            let view = self.db.view(&project)?;
            ensure!(
                digest(&view.spec) == approved_spec,
                "project changed during installation"
            );
            let policy = self.db.charter(&project)?;
            let grant = policy
                .current()
                .execution_grant(&self.db.identity().id(), now())?;
            settings.match_existing_local(&view, grant.trusted)?;
        }
        let rt = self.clone();
        // Normal settings validation verifies the complete guest image and
        // rechecks the configuration generation before one atomic local save.
        tokio::task::spawn_blocking(move || rt.apply_settings(settings, Some(&token))).await??;
        Ok(json!({"updated":true,"change":change}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_recognize_standard_paths_and_pin_all_settings() -> Result<()> {
        let from = Path::new("/offline/first.app");
        let suffix = if cfg!(target_os = "macos") {
            "Contents/MacOS"
        } else {
            "bin"
        };
        let new = Path::new("/offline/second.app").join(suffix);
        let mut s = Settings::default();
        assert!(s.move_to(&new).is_none());
        let mut vm = PackagePaths::current(Path::new("/profile"))?.guest(&s.guest_defaults);
        vm.helper = from.join(suffix).join("kithrail-vm");
        if cfg!(target_os = "macos") {
            vm.image = resources(from).join("image");
        }
        s.vm = Some(vm);
        assert!(s.move_to(&from.join(suffix)).is_none());
        let first = s.move_to(&new).unwrap();
        assert_eq!(first.from, from);
        assert_eq!(first.to, Path::new("/offline/second.app"));
        s.max_tokens += 1;
        assert_ne!(first.id, s.move_to(&new).unwrap().id);
        s.vm.as_mut().unwrap().image = PathBuf::from("/custom");
        assert!(s.move_to(&new).is_none());
        Ok(())
    }
}
