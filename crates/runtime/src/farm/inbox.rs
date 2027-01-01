//! A supervised inbox only exists for the lifetime of its reviewed grant.
//! Its opaque name is daemon-generated. Persist cleanup hints, never
//! permission to resume polling after a restart.
use super::*;
use std::{fs, path::Path};

pub(super) const INDEX: &str = "private-farm/inbox-cleanup/v1";
const MAX_FOLDERS: usize = 32;
pub(super) fn name(token: &str) -> String {
    format!("farm-inbox-{}", digest(&("scheduler-folder/v1", token)))
}
fn valid(name: &str) -> bool {
    name.strip_prefix("farm-inbox-").is_some_and(hash)
}

#[derive(Default, Clone)]
pub(super) struct Session {
    folder: Id,
    checked_at: u64,
    accepted: u64,
    stopped: u64,
    rejected: u64,
}
impl Session {
    pub(super) fn public(&self) -> Value {
        json!({"folder":self.folder,"checked_at":self.checked_at,"accepted":self.accepted,
        "stopped":self.stopped,"rejected":self.rejected})
    }
    fn update(&mut self, counts: &Value) {
        self.checked_at = now();
        self.accepted = self
            .accepted
            .saturating_add(counts["accepted"].as_u64().unwrap_or(0));
        self.stopped = self
            .stopped
            .saturating_add(counts["stopped"].as_u64().unwrap_or(0));
        self.rejected = self
            .rejected
            .saturating_add(counts["rejected"].as_u64().unwrap_or(0));
    }
}

fn retire(dir: &Path) -> Result<()> {
    if !dir.try_exists()? {
        return Ok(());
    }
    files::directory(dir)?;
    let health = dir.join("health.json");
    if health.try_exists()? {
        files::require_health(&health)?;
        fs::remove_file(health)?;
    }
    // Never recurse into an inbox. Preserve undelivered or unexpected files
    // for local owner inspection. No future session will poll that directory.
    fs::remove_dir(dir)?;
    Ok(())
}

impl Runtime {
    pub(super) fn watch_allowed(
        &self,
        state: &Inner,
        view: &View,
        signer: &str,
        mode: Mode,
        at: u64,
    ) -> Result<()> {
        ensure!(
            !self.stop.is_cancelled()
                && state.settings.contribution.enabled
                && !view.paused
                && state.offer.is_none()
                && state.focus.policy.projects.includes(&view.project)
                && state
                    .settings
                    .projects
                    .get(&view.project)
                    .is_some_and(|a| a.covers(view)),
            "Use an assigned, active project with local contribution enabled before starting an inbox"
        );
        self.check_public_watcher(state, view, signer, mode, at)
    }

    pub(super) fn new_inbox(&self, state: &mut Inner, token: &str) -> Result<Session> {
        let folder = name(token);
        ensure!(
            state.farm.folders.len() < MAX_FOLDERS,
            "Too many active private inboxes"
        );
        let dir = self.home.join(&folder);
        ensure!(!dir.try_exists()?, "Choose a fresh inbox");
        let mut folders = state.farm.folders.clone();
        ensure!(
            folders.insert(folder.clone()),
            "The scheduler inbox changed"
        );
        // Never track a path we did not create. A racing owner-created
        // directory must also never be touched by crash cleanup.
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&dir)?;
        }
        #[cfg(windows)]
        kithrail_windows::create_dir(&dir)?;
        files::directory(&dir)?;
        if let Err(error) = self.db.set_local(INDEX, &folders) {
            // No watcher was installed. Only remove an empty directory.
            let _ = fs::remove_dir(&dir);
            return Err(error);
        }
        state.farm.folders = folders;
        Ok(Session {
            folder,
            ..Default::default()
        })
    }

    pub(super) fn check_inbox(
        &self,
        state: &Inner,
        project: &str,
        folder: &str,
        request: &Request,
        at: u64,
    ) -> Result<()> {
        let grant = state.farm.grant(project, at)?;
        ensure!(
            grant.inbox.as_ref().is_some_and(|s| s.folder == folder) && valid(folder),
            "The supervised inbox stopped"
        );
        let view = self.access(project)?;
        self.watch_allowed(state, &view, &grant.signer, grant.mode, at)?;
        self.db
            .charter(project)?
            .current()
            .execution_grant(&self.db.identity().id(), at)?;
        self.check_pin(
            &view,
            grant.mode,
            grant
                .reviewed
                .as_deref()
                .context("Missing inbox approval")?,
        )?;
        let permitted = match request {
            Request::Health => true,
            Request::Submit { permit } => {
                permit.value.project == project && permit.value.signer == grant.signer
            }
            Request::Stop { id } => state
                .farm
                .active
                .values()
                .all(|a| a.permit.nonce != *id || a.permit.project == project),
            _ => false,
        };
        ensure!(
            permitted,
            "That scheduler request is outside the approved project"
        );
        Ok(())
    }

    fn retire_inboxes(&self) -> Result<()> {
        let abandoned = {
            let state = self.state.lock();
            let mut keep = std::collections::BTreeSet::new();
            for grant in state.farm.grants.values() {
                if let Some(session) = &grant.inbox {
                    keep.insert(session.folder.clone());
                }
            }
            state
                .farm
                .folders
                .difference(&keep)
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
        };
        if abandoned.is_empty() {
            return Ok(());
        }
        for folder in &abandoned {
            if !valid(folder) || retire(&self.home.join(folder)).is_err() {
                self.activity("","An inactive scheduler folder contains unprocessed files. Inspect the old inbox locally. It will not run again.",true);
            }
        }
        // Leave the recovery hint in the database until after the filesystem
        // pass. Grants added during I/O always have fresh one-time names.
        let mut state = self.state.lock();
        let mut folders = state.farm.folders.clone();
        folders.retain(|name| !abandoned.contains(name));
        self.db.set_local(INDEX, &folders)?;
        state.farm.folders = folders;
        Ok(())
    }

    pub(super) fn poll_inboxes(&self) -> Result<()> {
        self.expire_farm();
        let sessions = {
            let mut state = self.state.lock();
            if self.stop.is_cancelled() {
                state.end_all_farming();
            }
            state
                .farm
                .grants
                .iter()
                .filter_map(|(project, grant)| {
                    grant
                        .inbox
                        .as_ref()
                        .map(|s| (project.clone(), s.folder.clone()))
                })
                .collect::<Vec<_>>()
        };
        for (project, folder) in sessions {
            let result = files::supervised(&self.home.join(&folder), &mut |request| {
                self.farm_exchange(request, Some((&project, &folder)))
            });
            let mut state = self.state.lock();
            let Some(watch) = state
                .farm
                .grants
                .get_mut(&project)
                .and_then(|g| g.inbox.as_mut())
                .filter(|i| i.folder == folder)
            else {
                continue;
            };
            if let Ok(summary) = result {
                watch.update(&summary);
            } else {
                // A finished or unavailable project naturally loses its
                // session. A damaged live inbox must also suspend automatic
                // recreation, so a failed control cannot be bypassed.
                let pause = state.farm.public.paid(&project).is_some()
                    && self
                        .check_inbox(&state, &project, &folder, &Request::Health, now())
                        .is_ok();
                state.revoke_farm(&project);
                if pause {
                    state.pause_public(&self.db)?;
                }
                drop(state);
                let reason = if pause {
                    "Public pickup paused after a scheduler inbox failed. Check private controls and permissions before resuming."
                } else {
                    "Local inbox stopped and its scheduler grant was revoked. Check unreadable messages, folder privacy, project access, device limits and payment terms."
                };
                self.activity(&project, reason, true);
            }
        }
        self.retire_inboxes()
    }

    pub(crate) async fn watch_farm_inboxes(self: Arc<Self>) {
        loop {
            let stopping = self.stop.is_cancelled();
            if !self.state.lock().farm.folders.is_empty() {
                let rt = self.clone();
                if !matches!(
                    tokio::task::spawn_blocking(move || rt.poll_inboxes()).await,
                    Ok(Ok(()))
                ) {
                    {
                        let mut state = self.state.lock();
                        if state
                            .farm
                            .grants
                            .iter()
                            .any(|(p, g)| g.inbox.is_some() && state.farm.public.paid(p).is_some())
                        {
                            let _ = state.pause_public(&self.db);
                        }
                        state.end_all_farming();
                    }
                    self.activity("","Private scheduler inboxes stopped. Check the device storage before restarting them.",true);
                }
            }
            if stopping {
                break;
            }
            tokio::select! {
                _=self.stop.cancelled()=>{},
                _=tokio::time::sleep(Duration::from_secs(1))=>{}
            }
        }
    }
}
