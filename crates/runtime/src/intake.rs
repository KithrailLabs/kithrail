//! Only the active publisher with fresh local consent polls a project.
//! Disabled on restore, policy transfer or an explicit scope change. The
//! replicated actions contain snapshots, never provider or Git credentials.
use super::*;
use github::{Github, ReadIssues};

mod budget;
mod github;
#[cfg(test)]
pub(crate) mod tests;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeRequest {
    pub repository: Option<Id>,
    pub issue_hold: Option<farm::Mode>,
    pub selection: IssueSelection,
    pub follow_ups: bool,
    pub limit: u8,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Cursor {
    grant: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    issue_hold: Option<farm::Mode>,
    page: u32,
    last: u64,
    next: u64,
    scanned: usize,
    admitted: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skipped: Vec<github::Skipped>,
    problem: Option<String>,
}

impl Cursor {
    // Prior daemons only compare cursor.grant with the signed grant. Give
    // them a mismatch for restricted feeds, even if they ignore new fields.
    fn consent(grant: &str, mode: Option<farm::Mode>) -> Id {
        match mode {
            Some(mode) => digest(&("held-issue-consent/v1", grant, mode)),
            None => grant.to_owned(),
        }
    }

    fn authorizes(&self, grant: &str) -> bool {
        self.grant == Self::consent(grant, self.issue_hold)
    }

    fn same_source(&self, other: &Self) -> bool {
        self.grant == other.grant && self.issue_hold == other.issue_hold
    }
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

    fn can_import(&self, v: &View, cursor: &Cursor) -> Result<()> {
        self.intake_publisher(v)?;
        self.assigned(v)?;
        ensure!(
            v.active_intake().is_some_and(|(i, _)| cursor.authorizes(i)),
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
                .filter(|c| active.is_some_and(|(id, _)| c.authorizes(id)))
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
            self.can_import(v, c).err().map(|e| e.to_string())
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
        let capacity = if publisher && active.is_some_and(|(_, s)| s.issues.is_some()) {
            Some(budget::capacity(&self.db, budget::CHECK, now())?)
        } else {
            None
        };
        Ok(json!({
            "dismissible":dismissible,
            "publisher":publisher,
            "revision":v.intake_revision(),
            "active":active.is_some(),
            "settings":active.map(|(_, s)|s),
            "hold":reason, "cursor":cursor, "capacity":capacity,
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
        let assigned = self.assigned(&v)?;
        let issue_hold = request.issue_hold;
        if let Some(mode) = issue_hold {
            ensure!(
                request.repository.is_some(),
                "choose a GitHub issue source for a hold"
            );
            let charter = self.db.charter(project)?;
            self.state.lock().check_issue_hold(&charter, &v, mode)?;
        }
        let issues = if let Some(name) = request.repository {
            budget::check(&self.db, if approval.is_none() { 3 } else { 1 })?;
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
        let expected = match issue_hold {
            Some(mode) => digest(&("held-issue-source/v1", expected, mode, &assigned)),
            None => expected,
        };
        let Some(approval) = approval else {
            let mut preview =
                json!({"approval":expected,"scope":settings,"spec":spec,"project":project});
            if let Some(mode) = issue_hold {
                preview["issue_hold"] = json!(mode);
                preview["device"] = json!(self.db.identity().id());
                preview["revision"] = json!(v.intake_revision());
            }
            if let Some(feed) = &settings.issues {
                let page = github::page(api, feed, 1, &v).await?;
                let reports = page
                    .entries
                    .iter()
                    .map(|r| json!({"number":r.issue.number,"title":r.title}))
                    .collect::<Vec<_>>();
                preview["scanned"] = json!(page.scanned);
                preview["eligible"] = json!(reports);
                preview["skipped"] = json!(page.skipped);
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
        let updated = self.assigned(&current)?;
        if let Some(mode) = issue_hold {
            let charter = self.db.charter(project)?;
            self.state
                .lock()
                .check_issue_hold(&charter, &current, mode)?;
            ensure!(
                digest(&updated) == digest(&assigned),
                "publisher assignment changed. Inspect intake again"
            );
        }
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
                grant: Cursor::consent(&grant, issue_hold),
                issue_hold,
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

    fn enqueue(&self, project: &str, cursor: &Cursor, action: Action) -> Result<()> {
        // A network response never carries a standing right to post work.
        let v = self.access(project)?;
        self.can_import(&v, cursor)?;
        let mut state = self.state.lock();
        ensure!(
            state.settings.contribution.enabled && !self.stop.is_cancelled(),
            "node paused"
        );
        // The signed action must use the active grant in this same store
        // transaction. Also require the exact local consent observed before
        // reading GitHub, even if the shared project has not changed.
        let grant = match &action {
            Action::ImportIssue { grant, .. } | Action::FollowUp { grant, .. } => grant.clone(),
            _ => bail!("unsupported intake action"),
        };
        let check = |c: Cursor| {
            ensure!(
                c.same_source(cursor) && c.authorizes(&grant),
                "local intake consent changed"
            );
            Ok(())
        };
        if let (Some(mode), Action::ImportIssue { .. }) = (cursor.issue_hold, &action) {
            self.append_held_issue(&mut state, project, action, mode, &key(project), check)?;
        } else {
            self.db
                .append_from_local(project, &key(project), action, |current, c| {
                    check(c)?;
                    ensure!(
                        state
                            .settings
                            .projects
                            .get(project)
                            .is_some_and(|a| a.covers(current)),
                        "local consent changed"
                    );
                    Ok(())
                })?;
        }
        state.interrupt_discovery(project);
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
        let (grant, _) = v.active_intake().context("invalid intake scope")?;
        ensure!(cursor.authorizes(grant), "local intake consent changed");
        let page = github::page(api, feed, cursor.page, v).await?;
        cursor.scanned = page.scanned;
        cursor.skipped = page.skipped;
        let mut remaining = false;
        for entry in page.entries {
            if cursor.admitted >= available {
                remaining = true;
                break;
            }
            self.enqueue(
                &v.project,
                cursor,
                Action::ImportIssue {
                    grant: grant.to_owned(),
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

    fn prepare(
        &self,
        project: &str,
        manual: bool,
    ) -> Result<Option<(View, Cursor, IssueFeed, usize)>> {
        let Some(cursor) = self.db.local::<Cursor>(&key(project))? else {
            ensure!(!manual, "enable continuous work on this publisher first");
            return Ok(None);
        };
        let mut v = self.access(project)?;
        self.can_import(&v, &cursor)?;
        let settings = v.active_intake().context("invalid intake scope")?.1.clone();
        // Local, accepted follow-ups need no network and do not wait for the
        // GitHub timer or consume the slots reserved for new issue reports.
        while let Some(action) = v.next_suggestion() {
            self.enqueue(project, &cursor, action)?;
            v = self.access(project)?;
        }
        let Some(feed) = settings.issues else {
            return Ok(None);
        };
        let available = usize::from(settings.limit).saturating_sub(v.intake_count(true));
        if available == 0 || (!manual && cursor.next > now()) {
            return Ok(None);
        }
        Ok(Some((v, cursor, feed, available)))
    }

    async fn check_source(&self, project: &str, manual: bool, api: &impl ReadIssues) -> Result<()> {
        let _busy = self
            .intake_lock
            .try_lock()
            .context("another issue check is running")?;
        let Some((v, mut cursor, feed, available)) = self.prepare(project, manual)? else {
            return Ok(());
        };
        budget::check(&self.db, budget::CHECK)?;
        cursor.scanned = 0;
        cursor.admitted = 0;
        cursor.skipped.clear();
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
            .is_some_and(|c| c.same_source(&cursor))
        {
            self.db.set_local(&key(project), &cursor)?;
            self.bump("");
        }
        result
    }

    // Run every local follow-up before waiting on a remote. Select at most
    // one public page per tick. Persisted check times, with project ID as
    // tie breaker, prevent a busy publisher from starving later projects.
    fn next_source(&self, settings: &Settings) -> Result<Option<Id>> {
        let _busy = self
            .intake_lock
            .try_lock()
            .context("another issue check is running")?;
        let mut oldest = None;
        for project in settings.projects.keys() {
            if self.stop.is_cancelled() {
                return Ok(None);
            }
            // One revoked or stale source must not stop other projects.
            if let Ok(Some((_, cursor, _, _))) = self.prepare(project, false) {
                let candidate = (cursor.last, project);
                oldest =
                    Some(oldest.map_or(candidate, |previous| std::cmp::min(previous, candidate)));
            }
        }
        Ok(oldest.map(|(_, id)| id.clone()))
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
            if let Ok(Some(project)) = self.next_source(&settings) {
                let api = Github::new(&self.db);
                tokio::select! {
                    _ = self.stop.cancelled() => return,
                    _ = self.check_source(&project, false, &api) => {}
                }
            }
        }
    }
}
