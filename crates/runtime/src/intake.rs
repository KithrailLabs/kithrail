//! Only the active publisher with fresh local consent polls a project.
//! Disabled on restore, policy transfer or an explicit scope change. The
//! replicated actions contain snapshots, never provider or Git credentials.
use super::*;
use github::{Github, ReadIssues};

mod github;
#[cfg(test)]
pub(crate) mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeRequest {
    pub repository: Option<Id>,
    pub selection: IssueSelection,
    pub follow_ups: bool,
    pub limit: u8,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Cursor {
    grant: Id,
    page: u32,
    last: u64,
    next: u64,
    scanned: usize,
    admitted: usize,
    problem: Option<String>,
}

fn key(project: &str) -> String {
    format!("intake/{project}")
}

impl Runtime {
    fn intake_publisher(&self, v: &View) -> Result<()> {
        let charter = self.db.charter(&v.project)?;
        let policy = charter.current();
        let node = self.db.identity().id();
        ensure!(
            policy.publisher == node
                && policy.epoch == v.epoch
                && policy.grant(&node, now())?.trusted
                && self.db.pending(&v.project)? == 0,
            "intake needs the current, fully synchronized project publisher"
        );
        Ok(())
    }

    fn can_import(&self, v: &View, grant: &str) -> Result<()> {
        self.intake_publisher(v)?;
        self.assigned(v)?;
        ensure!(
            v.active_intake().is_some_and(|(i, _)| i == grant),
            "inspect and confirm continuous work on this publisher"
        );
        ensure!(
            !v.paused
                && self.state.lock().settings.contribution.enabled
                && !self.stop.is_cancelled(),
            "project or node contributions paused"
        );
        Ok(())
    }

    pub(super) fn intake_status(&self, v: &View) -> Result<Value> {
        let publisher = self.db.identity().id() == self.db.charter(&v.project)?.current().publisher;
        let active = v.active_intake();
        let cursor = if publisher {
            self.db
                .local::<Cursor>(&key(&v.project))?
                .filter(|c| active.is_some_and(|(id, _)| id == c.grant))
        } else {
            None
        };
        let reason = if !publisher
            || v.intake
                .as_ref()
                .and_then(|i| i.settings.as_ref())
                .is_none()
        {
            None
        } else if let Some(c) = &cursor {
            self.can_import(v, &c.grant).err().map(|e| e.to_string())
        } else {
            Some("Inspect and confirm this scope on the current publisher.".into())
        };
        let pending = v.pending_intake();
        let issues = pending
            .values()
            .filter(|o| matches!(o, Origin::Github { .. }))
            .count();
        let dismissible = if publisher {
            pending
                .keys()
                .filter(|k| v.dismissible(k))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        Ok(json!({
            "dismissible":dismissible,
            "publisher":publisher,
            "revision":v.intake_revision(),
            "active":active.is_some(),
            "settings":active.map(|(_, s)|s),
            "hold":reason, "cursor":cursor,
            "issues":issues, "follow_ups":pending.len() - issues
        }))
    }

    pub(super) async fn configure_intake(
        &self,
        project: &str,
        request: IntakeRequest,
        approval: Option<Id>,
    ) -> Result<Value> {
        self.configure_source(project, request, approval, &Github::new(&self.db))
            .await
    }

    async fn configure_source(
        &self,
        project: &str,
        request: IntakeRequest,
        approval: Option<Id>,
        api: &impl ReadIssues,
    ) -> Result<Value> {
        let _busy = self
            .intake_lock
            .try_lock()
            .context("another issue check is running")?;
        let v = self.access(project)?;
        self.intake_publisher(&v)?;
        self.assigned(&v)?;
        let issues = if let Some(name) = request.repository {
            let repo = v
                .spec
                .repos
                .iter()
                .find(|r| r.name == name && !r.writable.is_empty())
                .context("select an editable repository by its project name")?;
            Some(IssueFeed {
                remote: repo.remote.clone(),
                repository_id: github::identify(api, &repo.remote).await?,
                selection: request.selection,
            })
        } else {
            None
        };
        let settings = IntakeSettings {
            issues,
            follow_ups: request.follow_ups,
            limit: request.limit,
        };
        settings.check(&v.spec)?;
        let spec = digest(&v.spec);
        let expected = digest(&(
            "continuous-work/v1",
            project,
            self.db.identity().id(),
            &spec,
            v.epoch,
            v.intake_revision(),
            &settings,
        ));
        let Some(approval) = approval else {
            let mut preview =
                json!({"approval":expected,"scope":settings,"spec":spec,"project":project});
            if let Some(feed) = &settings.issues {
                let page = github::page(api, feed, 1, &v).await?;
                let reports = page
                    .entries
                    .iter()
                    .map(|r| json!({"number":r.issue.number,"title":r.title}))
                    .collect::<Vec<_>>();
                preview["scanned"] = json!(page.scanned);
                preview["eligible"] = json!(reports);
                preview["more"] = json!(page.next != 1);
            }
            return Ok(preview);
        };
        ensure!(
            approval == expected,
            "intake scope changed. Inspect this project again"
        );
        let current = self.access(project)?;
        self.intake_publisher(&current)?;
        self.assigned(&current)?;
        ensure!(
            current.epoch == v.epoch,
            "policy changed. Inspect intake again"
        );
        let grant = self.event(
            project,
            Action::Intake {
                previous: v.intake_revision().map(str::to_string),
                spec,
                settings: Some(settings),
            },
        )?;
        // A crash between these writes leaves a signed policy without local
        // consent. The operator can safely inspect and confirm it again.
        self.db.set_local(
            &key(project),
            &Cursor {
                grant,
                page: 1,
                ..Default::default()
            },
        )?;
        self.bump("");
        self.intake_status(&self.access(project)?)
    }

    pub(super) fn dismiss_intake(
        &self,
        project: &str,
        objective: Id,
        revision: u32,
    ) -> Result<Value> {
        self.intake_publisher(&self.access(project)?)?;
        self.event(
            project,
            Action::DismissIntake {
                objective,
                revision,
            },
        )?;
        self.interrupt_obsolete(project);
        self.intake_status(&self.access(project)?)
    }

    pub(super) fn disable_intake(&self, project: &str, revision: Id) -> Result<Value> {
        let v = self.access(project)?;
        self.intake_publisher(&v)?;
        self.event(
            project,
            Action::Intake {
                previous: Some(revision),
                spec: digest(&v.spec),
                settings: None,
            },
        )?;
        self.db.remove_local(&key(project))?;
        self.bump("");
        self.intake_status(&self.access(project)?)
    }

    fn enqueue(&self, project: &str, grant: &str, action: Action) -> Result<()> {
        // A network response never carries a standing right to post work.
        let v = self.access(project)?;
        self.can_import(&v, grant)?;
        let state = self.state.lock();
        ensure!(
            state.settings.contribution.enabled && !self.stop.is_cancelled(),
            "node paused"
        );
        self.db
            .append_from_local(project, &key(project), action, |current, c: Cursor| {
                ensure!(
                    c.grant == grant
                        && state
                            .settings
                            .projects
                            .get(project)
                            .is_some_and(|a| a.covers(current)),
                    "local consent changed"
                );
                Ok(())
            })?;
        drop(state);
        self.bump(project);
        Ok(())
    }

    async fn import_page(
        &self,
        v: &View,
        cursor: &mut Cursor,
        feed: &IssueFeed,
        available: usize,
        api: &impl ReadIssues,
    ) -> Result<()> {
        let page = github::page(api, feed, cursor.page, v).await?;
        cursor.scanned = page.scanned;
        let mut remaining = false;
        let mut seen = std::collections::BTreeSet::new();
        for entry in page.entries {
            if cursor.admitted >= available {
                remaining = true;
                break;
            }
            let text = entry.issue.description(&entry.title, &entry.body)?;
            if !seen.insert(text.to_ascii_lowercase()) {
                continue;
            }
            self.enqueue(
                &v.project,
                &cursor.grant,
                Action::ImportIssue {
                    grant: cursor.grant.clone(),
                    issue: entry.issue,
                    title: entry.title,
                    body: entry.body,
                },
            )?;
            cursor.admitted += 1;
        }
        if !remaining {
            cursor.page = page.next;
        }
        Ok(())
    }

    pub(super) async fn check_intake(&self, project: &str) -> Result<Value> {
        self.check_source(project, true, &Github::new(&self.db))
            .await?;
        self.intake_status(&self.access(project)?)
    }

    async fn check_source(&self, project: &str, manual: bool, api: &impl ReadIssues) -> Result<()> {
        let _busy = self
            .intake_lock
            .try_lock()
            .context("another issue check is running")?;
        let Some(mut cursor) = self.db.local::<Cursor>(&key(project))? else {
            ensure!(!manual, "enable continuous work on this publisher first");
            return Ok(());
        };
        let mut v = self.access(project)?;
        self.can_import(&v, &cursor.grant)?;
        let settings = v.active_intake().context("invalid intake scope")?.1.clone();
        // Local, accepted follow-ups need no network and do not wait for the
        // GitHub timer or consume the slots reserved for new issue reports.
        while let Some(action) = v.next_suggestion() {
            self.enqueue(project, &cursor.grant, action)?;
            v = self.access(project)?;
        }
        let Some(feed) = settings.issues else {
            return Ok(());
        };
        let available = usize::from(settings.limit).saturating_sub(v.intake_count(true));
        if available == 0 || (!manual && cursor.next > now()) {
            return Ok(());
        }
        let retry = self.db.local::<u64>(github::RETRY)?.unwrap_or(0);
        ensure!(
            retry <= now(),
            "GitHub requested a delay before the next issue check"
        );
        cursor.scanned = 0;
        cursor.admitted = 0;
        cursor.last = now();
        cursor.next = now() + 900;
        cursor.problem = None;
        // Reserve the polling window before network I/O, including on restart.
        self.db.set_local(&key(project), &cursor)?;
        let result = self
            .import_page(&v, &mut cursor, &feed, available, api)
            .await;
        cursor.problem = result.as_ref().err().map(ToString::to_string);
        cursor.next = cursor
            .next
            .max(self.db.local::<u64>(github::RETRY)?.unwrap_or(0));
        if self
            .db
            .local::<Cursor>(&key(project))?
            .is_some_and(|c| c.grant == cursor.grant)
        {
            self.db.set_local(&key(project), &cursor)?;
            self.bump("");
        }
        result
    }

    pub(super) async fn watch_intake(self: Arc<Self>) {
        let mut ticks = tokio::time::interval(Duration::from_secs(15));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! { _ = self.stop.cancelled() => return, _ = ticks.tick() => {} }
            let settings = self.settings();
            if !settings.contribution.enabled {
                continue;
            }
            let api = Github::new(&self.db);
            for project in settings.projects.keys() {
                tokio::select! {
                    _ = self.stop.cancelled() => return,
                    // Fail closed, keep the other projects running. The
                    // publisher sees the current hold or last HTTP error.
                    _ = self.check_source(project, false, &api) => {}
                }
            }
        }
    }
}
