//! Exclusive, local-only setup operations. One team enrollment commits as a unit.
//! Cancellation affects this configuration attempt, never other projects.
use super::*;

#[derive(Serialize, Clone)]
pub(crate) struct Installation {
    pub kind: &'static str,
    pub id: Id,
    pub project: Id,
    pub index: usize,
    pub count: usize,
    pub model: Id,
    pub received: u64,
    pub total: u64,
    pub phase: &'static str,
    #[serde(skip)]
    token: CancellationToken,
    #[serde(skip)]
    interrupted: Option<&'static str>,
    #[serde(skip)]
    trial_memory: Option<TrialMemory>,
}
#[derive(Clone)]
struct TrialMemory {
    before_mib: u64,
    model_mib: u32,
}
pub(super) struct SetupGuard<'a> {
    runtime: &'a Runtime,
    id: Id,
}
impl Inner {
    pub(super) fn interrupt_setup(&mut self, reason: &'static str) {
        // Preserve the first stop cause, including an explicit owner cancellation.
        if let Some(active) = self
            .installation
            .as_mut()
            .filter(|s| !s.token.is_cancelled())
        {
            active.interrupted = Some(reason);
            active.token.cancel();
        }
    }
    pub(super) fn testing_hardware(&self) -> bool {
        self.installation
            .as_ref()
            .is_some_and(|v| matches!(v.kind, "guest" | "model_test" | "trial"))
    }
    // A fixed manual test doesn't enroll a worker or change the background
    // contribution setting. Continue honoring the owner's operating limits.
    fn test_blocked(&self) -> Option<&'static str> {
        let mut limits = self.settings.contribution.clone();
        limits.enabled = true;
        let at = now();
        if !self.fresh_reading(at) {
            return Some(physical::WAITING_FOR_READING);
        }
        limits.blocked(&self.health, at, false)
    }
    // Report the same launch conditions in the dashboard and at reservation.
    // Check headroom once. A running guest already occupies its allocation.
    pub(super) fn diagnostic_wait(&self, mib: u32) -> Option<&'static str> {
        if !self.jobs.is_empty() {
            return Some("wait for the current jobs to finish before a hardware test");
        }
        self.test_blocked().or_else(|| {
            (self.health.free_mib
                < u64::from(mib) + u64::from(self.settings.contribution.min_free_mib))
            .then_some("insufficient free memory for the hardware test")
        })
    }
    pub(super) fn trial_active(&self) -> bool {
        self.installation
            .as_ref()
            .is_some_and(|i| i.kind == "trial")
    }
    /// Only consider the memory lost since the comparison began, up to
    /// the model's estimate. A download cannot free a resident model.
    pub(super) fn trial_worker(&self) -> Option<(CancellationToken, u64)> {
        let active = self.installation.as_ref()?;
        let memory = active.trial_memory.as_ref()?;
        let used = memory.before_mib.saturating_sub(self.health.free_mib);
        Some((active.token.clone(), used.min(u64::from(memory.model_mib))))
    }
    pub(super) fn interrupt_trial(&self, project: Option<&str>) {
        if let Some(active) = self
            .installation
            .as_ref()
            .filter(|i| i.kind == "trial" && project.is_none_or(|p| i.project == p))
        {
            active.token.cancel();
        }
    }
    pub(super) fn interrupt_unsafe_test(&mut self) {
        if self.trial_active() {
            if self.trial_hold().is_some() {
                self.interrupt_trial(None);
            }
            return;
        }
        if self.testing_hardware()
            && let Some(reason) = self.test_blocked()
            && let Some(test) = self.installation.as_mut()
            && !test.token.is_cancelled()
        {
            // A fresh pressure reading may arrive while the guest or the
            // model worker is shutting down. Preserve the first reason.
            test.interrupted = Some(reason);
            test.token.cancel();
        }
    }
}
impl Runtime {
    fn diagnostic_guest(&self) -> Result<(kithrail_isolation::Config, CancellationToken)> {
        let (settings, token) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        let config = match settings.vm {
            Some(config) => config,
            None => self.bundled_vm(&settings.guest_defaults)?,
        };
        Ok((config, token))
    }
    pub(super) async fn check_guest(&self) -> Result<kithrail_isolation::GuestTest> {
        let (config, token) = self.diagnostic_guest()?;
        let vm = kithrail_isolation::diagnostic_config(config)?;
        let active = self.reserve_setup("", 2, &token, Some(vm.limits.memory_mib))?;
        std::fs::create_dir_all(&vm.scratch).context("could not prepare guest storage")?;
        active.hardware_result(kithrail_isolation::test_guest(vm, token).await)
    }
    pub(super) async fn check_graphics(
        &self,
        blender: bool,
        preview: bool,
    ) -> Result<kithrail_isolation::GraphicsTest> {
        let (config, token) = self.diagnostic_guest()?;
        let vm = kithrail_isolation::graphics_config(config, blender)?;
        let active = self.reserve_setup("", 1, &token, Some(vm.limits.memory_mib))?;
        active.update(|item| item.phase = if blender { "blender" } else { "godot" });
        std::fs::create_dir_all(&vm.scratch).context("could not prepare guest storage")?;
        active.hardware_result(kithrail_isolation::test_graphics(vm, blender, preview, token).await)
    }
    pub(super) fn diagnostic_model(
        &self,
        token: &CancellationToken,
        model: &kithrail_inference::Model,
    ) -> Result<SetupGuard<'_>> {
        let progress = self.reserve_setup("", 1, token, Some(model.ram_mib))?;
        progress.model(1, model);
        progress.ollama(true);
        Ok(progress)
    }

    pub(super) fn start_install(
        &self,
        p: &str,
        count: usize,
        token: &CancellationToken,
    ) -> Result<SetupGuard<'_>> {
        self.reserve_setup(p, count, token, None)
    }
    pub(super) fn reserve_trial(
        &self,
        project: &str,
        token: &CancellationToken,
    ) -> Result<SetupGuard<'_>> {
        let progress = self.reserve_setup(project, 1, token, Some(0))?;
        progress.trial("preparing", "Comparing the local team", 0);
        if let Some(reason) = self.state.lock().trial_hold() {
            bail!(reason)
        }
        Ok(progress)
    }
    fn reserve_setup(
        &self,
        p: &str,
        count: usize,
        token: &CancellationToken,
        diagnostic_mib: Option<u32>,
    ) -> Result<SetupGuard<'_>> {
        let mut state = self.state.lock();
        ensure!(
            state.installation.is_none(),
            "another local setup is active"
        );
        ensure!(
            !token.is_cancelled() && !self.stop.is_cancelled(),
            "setup cancelled"
        );
        if let Some(mib) = diagnostic_mib
            && let Some(reason) = state.diagnostic_wait(mib)
        {
            bail!("Hardware test unavailable · {reason}")
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.db.prepay_compute()?;
        state.installation = Some(Installation {
            kind: if diagnostic_mib.is_some() {
                "guest"
            } else {
                "models"
            },
            id: id.clone(),
            project: p.into(),
            index: 0,
            count,
            model: String::new(),
            received: 0,
            total: 0,
            phase: "preparing",
            token: token.clone(),
            interrupted: None,
            trial_memory: None,
        });
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(SetupGuard { runtime: self, id })
    }
    pub(super) fn cancel_install(&self, id: &str) -> Result<()> {
        let state = self.state.lock();
        let install = state
            .installation
            .as_ref()
            .filter(|v| v.id == id)
            .context("that setup is no longer active")?;
        ensure!(!install.token.is_cancelled(), "setup has already finished");
        install.token.cancel();
        Ok(())
    }
}
impl SetupGuard<'_> {
    pub(super) fn hardware_result<T>(&self, result: Result<T>) -> Result<T> {
        let state = self.runtime.state.lock();
        let setup = state
            .installation
            .as_ref()
            .filter(|i| i.id == self.id)
            .context("hardware test no longer active")?;
        if let Some(reason) = setup.interrupted {
            bail!("Hardware test interrupted · {reason}");
        }
        ensure!(!setup.token.is_cancelled(), "Hardware test cancelled");
        result
    }

    fn update(&self, set: impl FnOnce(&mut Installation)) {
        let mut state = self.runtime.state.lock();
        if let Some(item) = state.installation.as_mut().filter(|v| v.id == self.id) {
            set(item);
            self.runtime.revision.fetch_add(1, Ordering::AcqRel);
        }
    }
    pub(super) fn model(&self, index: usize, model: &kithrail_inference::Model) {
        self.update(|p| {
            p.index = index;
            p.model = model.name.clone();
            p.received = 0;
            p.total = model.bytes;
            p.phase = "preparing";
        });
    }
    pub(super) fn package(&self, index: usize, name: &str, received: u64, total: u64) {
        self.update(|p| {
            p.index = index;
            p.kind = "cargo";
            p.model = name.into();
            p.total = total;
            p.received = received;
            p.phase = "preparing";
        });
    }
    pub(super) fn snapshot(&self, received: u64, total: u64) {
        self.update(|p| {
            p.kind = "snapshot";
            p.received = received;
            p.total = total;
            p.phase = "preparing";
        });
    }
    pub(super) fn trial(&self, phase: &'static str, model: &str, total: u64) {
        self.update(|item| {
            item.kind = "trial";
            item.phase = phase;
            item.model = model.into();
            item.received = 0;
            item.total = total;
            item.trial_memory = None;
        });
    }
    pub(super) fn trial_test(&self, model: &str, model_mib: u32) {
        // Newly downloaded challengers have no registered binding yet.
        let before_mib = self.runtime.state.lock().health.free_mib;
        self.update(|item| {
            item.phase = "testing";
            item.model = model.into();
            item.received = 0;
            item.total = 0;
            item.trial_memory = Some(TrialMemory {
                before_mib,
                model_mib,
            });
        });
    }
    pub(super) fn ollama(&self, test: bool) {
        self.update(|p| {
            p.kind = if test { "model_test" } else { "ollama" };
            if test {
                p.phase = "testing";
            }
        });
    }
    pub(super) fn received(&self, bytes: u64) {
        self.update(|p| {
            p.received = bytes;
            p.phase = if bytes == p.total {
                "verifying"
            } else if p.kind == "ollama" {
                "copying"
            } else {
                "downloading"
            };
        });
    }
    pub(super) fn finalizing(&self) {
        self.update(|p| {
            p.phase = "finalizing";
            p.trial_memory = None;
        });
    }
}
impl Drop for SetupGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.runtime.state.lock();
        if state.installation.as_ref().is_some_and(|i| i.id == self.id) {
            state.installation = None;
            self.runtime.revision.fetch_add(1, Ordering::AcqRel);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn manual_guest_checks_are_exclusive_interruptible_and_local() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let runtime = Runtime::new(
            Store::open(
                temp.path().join("test.sqlite"),
                kithrail_identity::Identity::generate(),
            )?,
            temp.path().into(),
            None,
        )?;
        let token = || runtime.state.lock().configuration.child_token();
        let first = token();
        let reserve = |t: &CancellationToken| runtime.reserve_setup("", 2, t, Some(512));
        assert!(reserve(&first).is_err());
        let mut sample = Health {
            free_mib: 8192,
            on_ac: Some(false),
            ..Default::default()
        };
        runtime.pressure(sample.clone());
        assert!(reserve(&first).is_err());
        sample.on_ac = Some(true);
        sample.free_mib = 1200;
        runtime.pressure(sample.clone());
        assert!(reserve(&first).is_err());
        sample.free_mib = u64::from(runtime.settings().contribution.min_free_mib) + 512;
        runtime.pressure(sample.clone());
        assert_eq!(runtime.state.lock().diagnostic_wait(512), None);
        assert_eq!(
            runtime.state.lock().diagnostic_wait(1536),
            Some("insufficient free memory for the hardware test")
        );
        sample.free_mib = 8192;
        runtime.pressure(sample.clone());
        let active = reserve(&first)?;
        assert!(runtime.state.lock().testing_hardware());
        assert!(reserve(&token()).is_err());
        assert!(runtime.start_install("p", 1, &token()).is_err());
        assert!(!runtime.settings().contribution.enabled);
        sample.memory_pressure = true;
        runtime.pressure(sample.clone());
        assert!(first.is_cancelled());
        let mut later = sample.clone();
        later.on_ac = Some(false);
        runtime.pressure(later);
        assert_eq!(
            active.hardware_result(Ok(())).unwrap_err().to_string(),
            "Hardware test interrupted · Memory pressure"
        );
        drop(active);
        assert!(reserve(&token()).is_err());
        sample.memory_pressure = false;
        runtime.pressure(sample);
        let next = token();
        let active = reserve(&next)?;
        runtime.stop_local()?;
        assert!(next.is_cancelled());
        assert_eq!(
            active.hardware_result(Ok(())).unwrap_err().to_string(),
            "Hardware test cancelled"
        );
        drop(active);
        assert!(!runtime.state.lock().testing_hardware());
        assert!(!runtime.settings().contribution.enabled);
        assert!(runtime.db.projects()?.is_empty());
        assert!(
            serde_json::from_value::<Control>(json!({"op":"check_guest","argv":["make"]})).is_err()
        );
        for field in [
            "argv",
            "script",
            "source",
            "project",
            "output",
            "image",
            "helper",
            "path",
            "memory_mib",
        ] {
            assert!(
                serde_json::from_value::<Control>(json!({"op":"check_graphics",(field):"other"}))
                    .is_err(),
                "{field}"
            );
        }
        assert!(matches!(
            serde_json::from_value::<Control>(json!({"op":"check_graphics"}))?,
            Control::CheckGraphics {
                blender: false,
                preview: false
            }
        ));
        Ok(())
    }
}
