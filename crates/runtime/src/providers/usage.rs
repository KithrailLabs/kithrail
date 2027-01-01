//! Account-scoped quota snapshots are private hints. A fresh denial blocks
//! sibling agents. A snapshot never authorizes a turn or releases a hold.
use super::*;
use kithrail_providers::{CodexStatus, WindowPolicy};
use kithrail_store::TokenTotals;

mod claude;

const FRESH_SECONDS: u64 = 300;
const CODEX: &str = "codex-included";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Reading {
    pub at: u64,
    pub status: CodexStatus,
}

impl Reading {
    fn fresh(&self, at: u64) -> bool {
        at.checked_sub(self.at)
            .is_some_and(|age| age < FRESH_SECONDS)
            && [self.status.resets_at, self.status.secondary_resets_at]
                .into_iter()
                .chain(self.status.additional.iter().map(|window| window.resets_at))
                .flatten()
                .all(|reset| reset > at)
    }

    fn allows(&self, allowance: &Allowance, urgent: bool, at: u64) -> bool {
        self.status.allows(
            WindowPolicy {
                reserve: allowance.reserve_percent,
                emergency: allowance.emergency_percent,
                urgent,
            },
            at,
        )
    }
}

#[derive(Serialize)]
pub(crate) struct AccountSummary {
    tokens: TokenTotals,
    subscription: Option<Reading>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    claude_windows: Vec<claude::Window>,
    fresh: bool,
    routine: bool,
    directed: bool,
}

fn reading(db: &Store, account: &str) -> Result<Option<Reading>> {
    if account == CLAUDE_PERSONAL {
        return Ok(None);
    }
    db.local(&format!("limits/account/{account}"))
}

/// Return the highest current quota pressure in basis points. Local budgets
/// can be more restrictive. Usage percentages are never added together.
pub(crate) fn window_pressure(
    db: &Store,
    b: &Binding,
    allowance: &Allowance,
    urgent: bool,
    at: u64,
) -> Result<u16> {
    if matches!(b.endpoint, Endpoint::ClaudeCode { .. }) {
        ensure!(
            b.payment.account() == Some(CLAUDE_PERSONAL),
            "invalid Claude Code account alias"
        );
        return claude::pressure(db, &b.model, allowance, urgent, at);
    }
    if matches!(b.endpoint, Endpoint::Codex { .. })
        && let Some(account) = b.payment.account()
        && let Some(sample) = reading(db, account)?
        && sample.fresh(at)
    {
        ensure!(
            sample.allows(allowance, urgent, at),
            "included account unavailable or reserved"
        );
        let s = &sample.status;
        let mut pressure = 0;
        for w in s.windows() {
            let used = w.used;
            let window = w.resets_at.zip(w.minutes).and_then(|(end, mins)| {
                let start = end.checked_sub(mins.checked_mul(60)?)?;
                Some((start, end))
            });
            let portion = kithrail_scheduler::Funding::account(
                100_u64.saturating_sub(used),
                100,
                window,
                at,
                false,
            );
            pressure = pressure.max(portion.scarcity);
        }
        return Ok(pressure);
    }
    Ok(0)
}

struct PendingCheck {
    configuration: CancellationToken,
    last_reading: Option<u64>,
}

impl Runtime {
    pub(crate) fn observe_limits(&self, account: &str, status: &CodexStatus) -> Result<()> {
        ensure!(
            valid_name(account) && account != CLAUDE_PERSONAL,
            "invalid account alias"
        );
        self.db.set_local(
            &format!("limits/account/{account}"),
            &Reading {
                at: now(),
                status: status.clone(),
            },
        )?;
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    pub(crate) fn account_summary(
        &self,
        account: &str,
        a: &Allowance,
        tokens: TokenTotals,
    ) -> Result<AccountSummary> {
        let at = now();
        let subscription = reading(&self.db, account)?;
        let permits = |urgent| {
            subscription
                .as_ref()
                .is_some_and(|s| s.fresh(at) && s.allows(a, urgent, at))
        };
        Ok(AccountSummary {
            tokens,
            fresh: subscription.as_ref().is_some_and(|s| s.fresh(at)),
            routine: permits(false),
            directed: permits(true),
            claude_windows: if account == CLAUDE_PERSONAL {
                claude::summary(&self.db, a, at)?
            } else {
                Vec::new()
            },
            subscription,
        })
    }

    // One read per active account, independent of model and project count.
    fn subscription_due(&self, at: u64) -> Result<Option<PendingCheck>> {
        let (configuration, active) = {
            let inner = self.state.lock();
            if inner
                .settings
                .contribution
                .blocked(&inner.health, at, false)
                .is_some()
                || inner.jobs.values().any(|job| {
                    job.provider
                        .as_ref()
                        .is_some_and(|p| p.binding().payment.account() == Some(CODEX))
                })
            {
                return Ok(None);
            }
            let projects = inner
                .settings
                .bindings
                .values()
                .filter(|b| {
                    !b.disabled
                        && b.payment.account() == Some(CODEX)
                        && matches!(b.endpoint, Endpoint::Codex { .. })
                        && b.payment.validate("codex", at).is_ok()
                })
                .flat_map(|b| b.projects.iter().cloned())
                .collect::<BTreeSet<_>>();
            (inner.configuration.child_token(), projects)
        };
        if active.is_empty()
            || !active.iter().any(|p| {
                self.db.view(p).is_ok_and(|v| {
                    !v.paused
                        && v.spec.allowed_providers.contains("codex")
                        && self.db.charter(p).is_ok_and(|c| {
                            c.current()
                                .execution_grant(&self.db.identity().id(), at)
                                .is_ok()
                        })
                })
            })
        {
            return Ok(None);
        }
        let grant = self
            .db
            .local::<Authorization>(&format!("account-authorization/{CODEX}"))?;
        if !grant.is_some_and(|g| {
            g.provider == "codex"
                && g.payment.account() == Some(CODEX)
                && g.payment.validate("codex", at).is_ok()
        }) {
            return Ok(None);
        }
        let previous = reading(&self.db, CODEX)?;
        if let Some(old) = &previous
            && old.fresh(at)
            && self.db.account_usage(CODEX)?.tokens.updated < old.at
        {
            return Ok(None);
        }
        Ok(Some(PendingCheck {
            configuration,
            last_reading: previous.map(|v| v.at),
        }))
    }

    // Never start a provider from a path supplied by a settings import.
    async fn refresh_subscription(&self) -> Result<()> {
        let Some(PendingCheck {
            configuration,
            last_reading,
        }) = self.subscription_due(now())?
        else {
            return Ok(());
        };
        let Endpoint::Codex { executable, home } = self.codex_endpoint()? else {
            unreachable!()
        };
        let login = login::guard(&self.db, "codex", CODEX, login::Use::Assigned);
        let status = tokio::select! {
            biased;
            _=self.stop.cancelled()=>return Ok(()),
            _=configuration.cancelled()=>return Ok(()),
            result=kithrail_providers::codex_status_checked(&executable, &home,Some(&login))=>result?,
        };
        let state = self.state.lock();
        if !configuration.is_cancelled()
            && state.settings.contribution.enabled
            && reading(&self.db, CODEX)?.map(|v| v.at) == last_reading
        {
            self.observe_limits(CODEX, &status)?;
        }
        Ok(())
    }

    pub(crate) async fn watch_subscription(self: Arc<Self>) {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _=self.stop.cancelled()=>return,
                _=tick.tick()=>{}
            }
            if self.refresh_subscription().await.is_err() {
                // Retain the prior timestamp. The display marks it stale,
                // and the provider itself must still pass live admission.
                tracing::debug!("included allowance check unavailable");
            }
            #[cfg(unix)]
            if self.refresh_blocked_claude().await.is_err() {
                tracing::debug!("Claude Code window check unavailable");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    fn binding(id: &str) -> Binding {
        Binding {
            generation: None,
            id: id.into(),
            endpoint: Endpoint::Codex {
                executable: "/example".into(),
                home: "/sample".into(),
            },
            payment: Payment::Included {
                account: CODEX.into(),
                overages_disabled: true,
                expires: now() + 3600,
            },
            model: id.into(),
            family: "Test".into(),
            context: 8192,
            skills: ["plan".into()].into(),
            projects: ["sample".into()].into(),
            disabled: false,
        }
    }

    #[test]
    fn included_refresh_cannot_hide_a_changed_worker_or_grant() {
        let mut before = Settings::default();
        let worker = binding("worker");
        let mut renewed = worker.clone();
        if let Payment::Included { expires, .. } = &mut renewed.payment {
            *expires += 3600;
        }
        let auth = Authorization {
            provider: "codex".into(),
            payment: renewed.payment.clone(),
        };
        before.bindings.insert(worker.id.clone(), worker);
        let mut after = before.clone();
        after.bindings.insert(renewed.id.clone(), renewed);
        assert!(auth.payment_only(before.clone(), &after));
        let mut replaced = after.clone();
        replaced.bindings.get_mut("worker").unwrap().generation = Some(id());
        assert!(!auth.payment_only(before.clone(), &replaced));
        after.bindings.get_mut("worker").unwrap().skills.clear();
        assert!(!auth.payment_only(before, &after));
    }

    #[test]
    fn adding_project_inputs_cannot_hide_existing_authority_changes() {
        let mut before = Settings::default();
        let worker = binding("worker");
        before.bindings.insert(worker.id.clone(), worker);
        let inputs = Assignment::new(ProjectSpec::observe("Railway", "Passenger information"));
        before.projects.insert("sample".into(), inputs.clone());
        let mut next = before.clone();
        next.projects.insert("new".into(), inputs.clone());
        next.projects
            .insert("other".into(), inputs.with_validation());
        assert!(before.adds_projects_only(&next));
        assert!(!before.adds_projects_only(&before));
        assert!(!next.adds_projects_only(&before));

        let reject = |change: fn(&mut Settings)| {
            let mut edited = next.clone();
            change(&mut edited);
            assert!(!before.adds_projects_only(&edited));
        };
        reject(|s| {
            s.projects.remove("sample");
        });
        reject(|s| s.projects.get_mut("sample").unwrap().validation = true);
        reject(|s| {
            s.projects
                .get_mut("sample")
                .unwrap()
                .roots
                .insert("repo".into(), "/changed".into());
        });
        reject(|s| s.projects.get_mut("new").unwrap().discover = true);
        reject(|s| {
            s.bindings
                .get_mut("worker")
                .unwrap()
                .projects
                .insert("new".into());
        });
        reject(|s| s.bindings.get_mut("worker").unwrap().generation = Some(id()));
        reject(|s| s.bindings.get_mut("worker").unwrap().disabled = true);
        reject(|s| s.bindings.get_mut("worker").unwrap().payment = Payment::Free);
        reject(|s| s.max_tokens /= 2);
        reject(|s| s.allowed_model_licenses.0.clear());
    }

    #[test]
    fn adding_workers_cannot_hide_other_changes_to_authority() {
        let mut before = Settings::default();
        let worker = binding("planner");
        let mut project = Assignment::new(ProjectSpec::observe("Routes", "Passenger information"));
        project.spec.allowed_providers.insert("codex".into());
        before.projects.insert("other".into(), project.clone());
        project
            .grants
            .insert(worker.id.clone(), worker.skills.clone());
        before.projects.insert("sample".into(), project);
        before.bindings.insert(worker.id.clone(), worker.clone());
        let mut next = before.clone();
        let mut new = binding("writer");
        new.payment = worker.payment.clone();
        new.projects = ["other".into()].into();
        next.projects
            .get_mut("other")
            .unwrap()
            .grants
            .insert(new.id.clone(), new.skills.clone());
        next.bindings.insert(new.id.clone(), new);
        assert_eq!(
            before.added_worker_project(&next, None).as_deref(),
            Some("other")
        );
        // A new model on an existing account must not refresh its allowance.
        assert!(
            before
                .added_worker_project(&next, Some(&worker.payment))
                .is_none()
        );
        let reject = |change: fn(&mut Settings)| {
            let mut edited = next.clone();
            change(&mut edited);
            assert!(before.added_worker_project(&edited, None).is_none());
        };
        reject(|s| s.projects.get_mut("sample").unwrap().grants.clear());
        reject(|s| s.projects.get_mut("other").unwrap().validation = true);
        reject(|s| s.projects.get_mut("other").unwrap().discover = true);
        reject(|s| s.projects.get_mut("other").unwrap().grants.clear());
        reject(|s| s.bindings.get_mut("planner").unwrap().generation = Some(id()));
        reject(|s| s.bindings.get_mut("planner").unwrap().payment = Payment::Free);
        reject(|s| s.bindings.get_mut("planner").unwrap().context /= 2);
        reject(|s| s.bindings.get_mut("writer").unwrap().generation = Some(id()));
        reject(|s| s.bindings.get_mut("writer").unwrap().disabled = true);
        reject(|s| {
            s.bindings
                .get_mut("writer")
                .unwrap()
                .projects
                .insert("sample".into());
        });
        reject(|s| s.allowed_model_licenses.0.clear());
        reject(|s| s.contribution.enabled = !s.contribution.enabled);
        reject(|s| s.guest_defaults.memory_mib *= 2);
    }

    #[tokio::test]
    async fn renewing_one_subscription_preserves_another_projects_inflight_plan() -> Result<()> {
        change_access_during_plan(false).await
    }

    #[tokio::test]
    async fn assigning_workers_preserves_another_projects_inflight_plan() -> Result<()> {
        change_access_during_plan(true).await
    }

    async fn change_access_during_plan(assign_workers: bool) -> Result<()> {
        struct Planner {
            binding: Binding,
            started: Notify,
            resume: Notify,
        }
        #[async_trait::async_trait]
        impl Provider for Planner {
            fn binding(&self) -> &Binding {
                &self.binding
            }
            async fn generate(
                &self,
                _: &Prompt,
                token: &CancellationToken,
                send: kithrail_providers::Stream,
            ) -> Result<Completion> {
                send(Update::Dispatched);
                self.started.notify_one();
                tokio::select! {
                    biased;
                    _ = token.cancelled() => bail!("interrupted after dispatch"),
                    _ = self.resume.notified() => (),
                }
                Ok(Completion {
                    text:
                        json!({"tasks":[{"title":"Build the passenger route index", "key":"index",
                        "domain":"code","criteria":["Route lookup finds the right destination"],
                        "depends":[],"risk":"routine","difficulty":2}],
                        "reason":"Single route change.","alternatives":[]})
                        .to_string(),
                    input: 10,
                    output: 2,
                    millis: 1,
                    peak_mib: 0,
                })
            }
        }

        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let allowance = Allowance {
            capacity: 8,
            ..Default::default()
        };
        let claude = |expires| Payment::Included {
            account: CLAUDE_PERSONAL.into(),
            overages_disabled: true,
            expires,
        };
        let mut settings = Settings::default();
        settings.contribution.enabled = true;
        settings.contribution.slots = 2;
        let mut a = binding("writer");
        a.endpoint = Endpoint::ClaudeCode {
            home: root.path().into(),
        };
        a.payment = claude(now() + 3600);
        let mut b = binding("planner");
        let title = "Plan a search index for passenger routes";
        for model in [&mut a, &mut b] {
            let mut spec = ProjectSpec::observe(&model.model, "Private timetable");
            spec.allowed_providers.insert(model.endpoint.kind().into());
            let p = db.create(spec.clone())?;
            db.append(
                &p,
                Action::Objective {
                    id: "routes".into(),
                    revision: 1,
                    title: title.into(),
                    priority: Priority::Directed,
                },
            )?;
            settings.projects.insert(p.clone(), Assignment::new(spec));
            model.projects = [p].into();
            settings.bindings.insert(model.id.clone(), model.clone());
            rt.authorize(
                Source {
                    provider: model.endpoint.kind().into(),
                    account: model.payment.account().unwrap().into(),
                },
                model.payment.clone(),
                allowance.clone(),
                false,
            )?;
        }
        rt.configure(settings)?;
        let planner = Arc::new(Planner {
            binding: b.clone(),
            started: Notify::new(),
            resume: Notify::new(),
        });
        let job = |binding: &Binding, provider: Arc<dyn Provider>| -> Result<Job> {
            let project = binding.projects.first().unwrap().clone();
            let view = db.view(&project)?;
            Ok(Job {
                key: format!("{project}/plan/routes/1"),
                project,
                epoch: view.epoch,
                spec: digest(&view.spec),
                task: None,
                agent: Some(workflow::identity(&db.identity().id(), binding)),
                op: Operation::Plan {
                    objective: "routes".into(),
                    revision: 1,
                },
                provider: Some(provider),
                token: rt.stop.child_token(),
                start: now(),
            })
        };
        let first = job(&a, rt.state.lock().adapters[&a.id].clone())?;
        let second = job(&b, planner.clone())?;
        let delay = now() + 60;
        {
            let mut state = rt.state.lock();
            state.health = Health {
                total_mib: 16384,
                free_mib: 8192,
                on_ac: Some(true),
                idle_secs: Some(3600),
                ..Default::default()
            };
            state.adapters.insert(b.id.clone(), planner.clone());
            state.jobs.insert(first.key.clone(), first.clone());
            state.jobs.insert(second.key.clone(), second.clone());
            state.retry.insert("provider/local".into(), delay);
        }
        let prompt = prompts::plan(title, &json!({}), 256);
        let turn = rt.generate(&second, &prompt, true);
        tokio::pin!(turn);
        tokio::select! {
            _ = planner.started.notified() => (),
            ended = &mut turn => { ended?; bail!("expected an in-flight call") }
        }
        let held = db.allowance(CODEX)?;
        assert_eq!(held.pending_work.len(), 1);
        // Enrolling another checkout while this call is in flight must
        // invalidate stale setup previews without interrupting either job.
        let old = rt.state.lock().configuration.child_token();
        let mut stations = ProjectSpec::observe("Stations", "Define station layouts");
        stations
            .allowed_providers
            .extend(["cursor".into(), "claude".into()]);
        let extra = db.create(stations)?;
        rt.control(Control::Assign {
            project: extra.clone(),
            roots: Default::default(),
            replicated: false,
        })
        .await?;
        assert!(old.is_cancelled());
        assert!(!first.token.is_cancelled() && !second.token.is_cancelled());
        rt.dispatch()?;
        {
            let state = rt.state.lock();
            assert!(state.settings.projects.contains_key(&extra));
            assert_eq!(state.jobs.len(), 2);
            assert_eq!(state.inflight.len(), 1);
            let reservation = held.outstanding.keys().next().unwrap();
            assert_eq!(state.inflight[reservation], second.key);
            assert_eq!(state.retry["provider/local"], delay);
            for active in [&first, &second] {
                assert!(Arc::ptr_eq(
                    &state.adapters[active.binding_id().unwrap()],
                    active.provider.as_ref().unwrap()
                ));
            }
        }
        assert_eq!(db.allowance(CODEX)?, held);
        let payment = claude(now() + 7200);
        if assign_workers {
            // This is the atomic settings + included account write made by
            // setup_provider after owner confirmation. No live provider call.
            let mut settings = rt.settings();
            let mut cursor = binding("composer-2.5");
            cursor.endpoint = Endpoint::Cursor {
                node: root.path().join("node"),
                adapter: root.path().join("adapter"),
            };
            cursor.projects = [extra.clone()].into();
            cursor.payment = Payment::Included {
                account: "cursor-personal".into(),
                expires: now() + 3600,
                overages_disabled: true,
            };
            settings
                .projects
                .get_mut(&extra)
                .unwrap()
                .grants
                .insert(cursor.id.clone(), cursor.skills.clone());
            settings.bindings.insert(cursor.id.clone(), cursor.clone());
            let auth = Authorization {
                provider: "cursor".into(),
                payment: cursor.payment.clone(),
            };
            let before = rt.state.lock().configuration.child_token();
            rt.apply_account(settings, Some(&before), Some((auth, allowance.clone())))?;
            assert!(before.is_cancelled());
            assert!(!first.token.is_cancelled() && !second.token.is_cancelled());
            assert_eq!(db.allowance(CODEX)?, held);
            assert_eq!(db.allowance("cursor-personal")?.spent, 0);
            rt.dispatch()?;
            let mut settings = rt.settings();
            settings
                .bindings
                .get_mut(&a.id)
                .unwrap()
                .projects
                .insert(extra.clone());
            settings
                .projects
                .get_mut(&extra)
                .unwrap()
                .grants
                .insert(a.id.clone(), a.skills.clone());
            rt.configure(settings)?;
            // Sharing the writer changes its adapter. Only the independent
            // planner can finish with its original validated adapter.
            let state = rt.state.lock();
            assert!(!Arc::ptr_eq(
                &state.adapters[&a.id],
                first.provider.as_ref().unwrap()
            ));
            assert_eq!(state.settings.bindings[&a.id].payment, a.payment);
            assert_eq!(
                state.settings.bindings[&cursor.id].projects,
                cursor.projects
            );
            assert_eq!(state.settings.bindings[&b.id].projects, b.projects);
            assert!(
                !state.settings.projects[&second.project]
                    .grants
                    .contains_key(&cursor.id)
            );
            assert!(!state.settings.projects[&extra].grants.contains_key(&b.id));
            assert_eq!(state.inflight.len(), 1);
        } else {
            rt.control(Control::AuthorizeProvider {
                source: Source {
                    provider: "claude".into(),
                    account: CLAUDE_PERSONAL.into(),
                },
                payment: payment.clone(),
                allowance: allowance.clone(),
                unused_only: false,
            })
            .await?;
            assert_eq!(rt.settings().bindings[&a.id].payment, payment);
        }
        assert!(first.token.is_cancelled());
        assert!(!second.token.is_cancelled());
        assert_eq!(db.allowance(CODEX)?, held);
        {
            let state = rt.state.lock();
            assert!(Arc::ptr_eq(
                &state.adapters[&b.id],
                second.provider.as_ref().unwrap()
            ));
            assert_eq!(state.retry["provider/local"], delay);
        }
        planner.resume.notify_one();
        turn.await?;
        let settled = db.allowance(CODEX)?;
        assert!(settled.pending_work.is_empty() && settled.outstanding.is_empty());
        assert_eq!((settled.spent, settled.billed_micros), (1, 0));
        assert_eq!(db.account_usage(CODEX)?.tokens.calls, 1);

        // Setup can carry an account update and a wider settings change together.
        let mut changed = rt.settings();
        changed.max_tokens /= 2;
        let auth = Authorization {
            provider: "claude".into(),
            payment: changed.bindings[&a.id].payment.clone(),
        };
        rt.apply_account(changed, None, Some((auth, allowance)))?;
        assert!(second.token.is_cancelled());
        Ok(())
    }

    #[test]
    fn claude_denial_blocks_admission_before_reserving_and_is_distinct_from_codex() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let mut b = binding("claude-opus-4-6");
        b.endpoint = Endpoint::ClaudeCode {
            home: root.path().to_owned(),
        };
        let ledger = Allowance {
            capacity: 10,
            ..Default::default()
        };
        assert!(window_pressure(&db, &b, &ledger, false, now()).is_err());
        b.payment = Payment::Included {
            account: CLAUDE_PERSONAL.into(),
            overages_disabled: true,
            expires: now() + 3600,
        };
        rt.observe_claude_limit(kithrail_providers::RateSignal {
            scope: kithrail_providers::LimitScope::SevenDayOpus,
            state: kithrail_providers::LimitState::Rejected,
            used: None,
            resets_at: Some(now() + 3600),
        })?;
        assert!(window_pressure(&db, &b, &ledger, true, now()).is_err());
        let err = crate::settings::quote(&db, &b, false).unwrap_err();
        assert!(
            err.to_string()
                .contains("Claude Code included usage unavailable")
        );
        assert!(db.allowance(CLAUDE_PERSONAL)?.outstanding.is_empty());
        assert_eq!(
            window_pressure(&db, &binding("other"), &ledger, false, now())?,
            0
        );
        b.model = "claude-sonnet-4-6".into();
        assert_eq!(window_pressure(&db, &b, &ledger, false, now())?, 0);
        Ok(())
    }

    #[test]
    fn percent_windows_constrain_all_siblings_without_refunding_calls() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let ledger = Allowance {
            capacity: 100,
            spent: 3,
            ..Default::default()
        };
        db.configure_allowance(CODEX, ledger.clone())?;
        let a = binding("alpha");
        let b = binding("beta");
        let pressure = quote(&db, &a, false)?.1.scarcity;
        let mut status = CodexStatus {
            authenticated: true,
            included: true,
            primary: Some(10),
            secondary: Some(67),
            ..Default::default()
        };
        rt.observe_limits(CODEX, &status)?;
        for model in [&a, &b] {
            let (cost, funding) = quote(&db, model, false)?;
            assert_eq!(cost.units, 1);
            assert!(funding.scarcity > pressure);
        }
        status.secondary = Some(90);
        rt.observe_limits(CODEX, &status)?;
        let snapshot = rt.account_status(CODEX)?;
        assert_eq!(snapshot["usage"]["routine"], false);
        assert_eq!(snapshot["usage"]["directed"], true);
        for model in [&a, &b] {
            assert!(exposure(&db, model, false).is_err());
            assert!(exposure(&db, model, true).is_ok());
        }
        status.primary = Some(95);
        rt.observe_limits(CODEX, &status)?;
        assert!(exposure(&db, &a, true).is_err());
        assert!(exposure(&db, &b, true).is_err());
        status.primary = Some(0);
        status.secondary = Some(0);
        status.included = false;
        rt.observe_limits(CODEX, &status)?;
        assert!(exposure(&db, &a, true).is_err());
        status.included = true;
        rt.observe_limits(CODEX, &status)?;
        assert!(exposure(&db, &b, false).is_ok());
        assert_eq!(db.allowance(CODEX)?, ledger);
        assert_eq!(db.account_usage(CODEX)?.tokens.calls, 0);
        assert!(rt.account_status("other")?["usage"]["subscription"].is_null());
        rt.withdraw_account(CODEX)?;
        assert!(reading(&db, CODEX)?.is_none());
        Ok(())
    }

    #[test]
    fn account_and_objective_agree_across_a_local_window_change() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let mut spec = ProjectSpec::observe("Sample", "Report the same budget on both screens");
        spec.allowed_providers.insert("codex".into());
        let project = db.create(spec.clone())?;
        let mut settings = Settings::default();
        settings
            .projects
            .insert(project.clone(), Assignment::new(spec));
        let payment = binding("alpha").payment;
        for name in ["alpha", "beta"] {
            let mut worker = binding(name);
            worker.projects = [project.clone()].into();
            worker.payment = payment.clone();
            settings.bindings.insert(worker.id.clone(), worker);
        }
        let at = now();
        let window = Allowance {
            capacity: 100,
            start: at - 60,
            reset: Some(at + 600),
            ..Default::default()
        };
        rt.apply_account(
            settings,
            None,
            Some((
                Authorization {
                    provider: "codex".into(),
                    payment,
                },
                window.clone(),
            )),
        )?;
        rt.event(
            &project,
            Action::Objective {
                id: "timetable".into(),
                revision: 1,
                title: "Check the timetable".into(),
                priority: Priority::Directed,
            },
        )?;
        let charge = kithrail_store::Exposure {
            units: 1,
            micros: 0,
        };
        db.reserve(CODEX, "unresolved".into(), charge.clone(), false)?;
        let check = |regular: u64, directed: u64| -> Result<()> {
            let status = rt.account_status(CODEX)?;
            assert_eq!(status["remaining"]["units"], regular);
            assert_eq!(status["urgent"]["units"], directed);
            let report = rt.outcome(&project, Some("timetable"), None)?;
            let rows = report["local_allowances"].as_array().unwrap();
            assert_eq!(rows.len(), 1, "sibling models share one grant");
            assert_eq!(rows[0]["remaining"], regular);
            assert_eq!(rows[0]["directed"], directed);
            assert_eq!(rows[0]["open"], 1);
            assert_eq!(rows[0]["authorized"], true);
            assert!(!report["local_allowances"].to_string().contains(CODEX));
            Ok(())
        };
        check(79, 94)?;
        // A fresh provider reading cannot reopen a device window.
        db.configure_allowance(
            CODEX,
            Allowance {
                reset: Some(at),
                ..window.clone()
            },
        )?;
        rt.observe_limits(
            CODEX,
            &CodexStatus {
                authenticated: true,
                included: true,
                primary: Some(0),
                ..Default::default()
            },
        )?;
        check(0, 0)?;
        db.configure_allowance(
            CODEX,
            Allowance {
                start: at,
                ..window
            },
        )?;
        check(79, 94)?;
        assert_eq!(db.allowance(CODEX)?.outstanding["unresolved"], charge);
        Ok(())
    }

    #[test]
    fn only_active_authorized_projects_poll_and_a_reset_only_requests_a_reading() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("usage"), Identity::generate())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let mut spec = ProjectSpec::observe("Sample", "Share one allowance");
        spec.allowed_providers.insert("codex".into());
        let project = db.create(spec.clone())?;
        let mut settings = Settings::default();
        settings.contribution.enabled = true;
        settings
            .projects
            .insert(project.clone(), Assignment::new(spec));
        let payment = binding("alpha").payment;
        for id in ["alpha", "beta"] {
            let mut b = binding(id);
            b.projects = [project.clone()].into();
            b.payment = payment.clone();
            settings.bindings.insert(b.id.clone(), b);
        }
        let at = now();
        let ledger = Allowance {
            capacity: 3,
            spent: 3,
            ..Default::default()
        };
        rt.apply_account(
            settings,
            None,
            Some((
                Authorization {
                    provider: "codex".into(),
                    payment,
                },
                ledger.clone(),
            )),
        )?;
        // An initial health reading is mandatory even for read-only checks.
        {
            let mut state = rt.state.lock();
            state.health = Health::default();
        }
        assert!(rt.subscription_due(at)?.is_none());
        rt.state.lock().health = Health {
            total_mib: 16384,
            free_mib: 8192,
            on_ac: Some(true),
            ..Default::default()
        };
        assert!(rt.subscription_due(at)?.is_some());
        let old = Reading {
            at,
            status: CodexStatus {
                authenticated: true,
                included: false,
                primary: Some(100),
                resets_at: Some(at + 60),
                ..Default::default()
            },
        };
        db.set_local(&format!("limits/account/{CODEX}"), &old)?;
        assert!(rt.subscription_due(at + 59)?.is_none());
        let pending = rt.subscription_due(at + 60)?.unwrap();
        assert_eq!(pending.last_reading, Some(at));
        db.pause_owned(true)?;
        assert!(rt.subscription_due(at + 60)?.is_none());
        db.pause_owned(false)?;
        assert!(rt.subscription_due(at + 60)?.is_some());
        // A fresh, favorable report does not refill the owner's local limit.
        rt.observe_limits(
            CODEX,
            &CodexStatus {
                authenticated: true,
                included: true,
                primary: Some(0),
                ..Default::default()
            },
        )?;
        for b in rt.settings().bindings.values() {
            assert!(exposure(&db, b, true).is_err());
        }
        assert_eq!(db.allowance(CODEX)?, ledger);
        rt.withdraw_account(CODEX)?;
        assert!(pending.configuration.is_cancelled());
        assert!(rt.subscription_due(at + FRESH_SECONDS + 2)?.is_none());
        Ok(())
    }

    #[test]
    fn old_and_future_reports_are_never_presented_as_live() {
        let mut reading = Reading {
            at: 1_000,
            status: CodexStatus::default(),
        };
        assert!(!reading.fresh(999));
        assert!(reading.fresh(1_000));
        assert!(reading.fresh(1_299));
        assert!(!reading.fresh(1_300));
        reading.status.resets_at = Some(1_200);
        reading.status.secondary_resets_at = Some(1_100);
        assert!(reading.fresh(1_099));
        assert!(!reading.fresh(1_100));
        reading
            .status
            .additional
            .push(kithrail_providers::CodexWindow {
                used: 1,
                resets_at: Some(1_010),
                minutes: Some(300),
            });
        assert!(!reading.fresh(1_010));
        assert!(reading.fresh(1_009));
    }
}
