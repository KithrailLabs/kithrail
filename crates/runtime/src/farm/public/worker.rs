//! Admit a verified public snapshot to an existing local worker. The
//! enrollment itself never runs a tool or executes repository instructions.
use super::*;
use crate::workflow;
use kithrail_providers::Binding;

fn assignment(v: &View, b: &Binding) -> Assignment {
    let mut a = Assignment::new(v.spec.clone());
    a.replicated_input = true;
    a.grants
        .insert(b.id.clone(), BTreeSet::from(["implement".into()]));
    a
}

// A second task may reuse exactly the enrollment created by the first
// one. A deleted assignment or a manual change must never be undone.
fn reusable(state: &Inner, v: &View, owner: &Authority) -> bool {
    let Some(binding) = state.settings.bindings.get(&owner.rules.binding) else {
        return false;
    };
    binding.projects.contains(&v.project)
        && state.settings.projects.get(&v.project).is_some_and(|a| {
            // Only a verified integration path can advance the approved
            // revision. Retain every other local permission exactly.
            let mut expected = assignment(v, binding);
            expected.spec = a.spec.clone();
            a.covers(v) && digest(a) == digest(&expected)
        })
}

impl Runtime {
    // receive_public already verified the recipient, signature, local
    // policy, listing limits and clock. Rotate only the listed task, never
    // the membership, the approved terms or an outstanding payment hold.
    pub(super) fn receive_next_public(
        &self,
        state: &mut Inner,
        packet: Delivery,
        at: u64,
    ) -> Result<Value> {
        let l = &packet.listing.value;
        let project = &l.project;
        let queue = &state.farm.public;
        let (owner, entry) = queue.active(project, at).context("public task inactive")?;
        let old = &entry.listing.value;
        ensure!(
            entry.has_slot(owner.rules.max_tasks_per_project)
                && old.publisher == l.publisher
                && old.policy == l.policy
                && old.license == l.license
                && old.language == l.language
                && old.expires_at == l.expires_at
                && old.issued_at <= l.issued_at
                && old.objective != l.objective
                && entry.previous.iter().all(|t| t.objective != l.objective)
                && l.agreement
                    .as_ref()
                    .is_none_or(|id| !queue.entries.values().any(|e| e.used_agreement(id))),
            "this public project was already seen or has different terms"
        );
        let invitation = Charter::join(self.db.identity(), &l.publisher, &packet.invite, at)?;
        l.charter(&invitation, at)?;
        let current = self.db.charter(project)?;
        l.charter(&current, at)?;
        if let Some(signed) = &packet.ticket {
            self.checked_contact(l, &current, signed, at)?;
        }
        let view = self.access(project)?;
        l.source(&view, owner.rules.max_snapshot_mib)?;
        ensure!(
            view.epoch == entry.epoch
                && view.publication_path(&old.spec).is_ok()
                && reusable(state, &view, owner)
                && self.db.pending(project)? == 0
                && view.tasks.get(&old.task).is_some_and(|task| {
                    matches!(
                        view.state(task, at),
                        State::Completed | State::Cancelled | State::Superseded
                    )
                })
                && view.active(&old.task, at).is_none()
                && view.state(&view.tasks[&l.task], at) == State::Ready
                && view.attempts.values().all(|a| a.task != l.task)
                && state.jobs.values().all(|job| job.project != *project)
                && state
                    .farm
                    .active
                    .values()
                    .all(|a| a.permit.project != *project),
            "wait for the previous listing to finish and the next task to synchronize"
        );
        let mut entries = queue.entries.clone();
        let next = entries.get_mut(project).context("missing public project")?;
        next.previous.push(PastTask {
            listing: entry.listing.hash(),
            objective: old.objective.clone(),
            agreement: old.agreement.clone(),
        });
        next.accepted_at = at;
        next.enrolled = false;
        if matches!(next.contact, Contact::Missing)
            && let Some(signed) = packet.ticket
        {
            next.contact = Contact::Pending(signed);
        }
        let project = project.clone();
        let id = packet.listing.hash();
        next.listing = packet.listing;
        self.db.set_local(RECORDS, &entries)?;
        state.farm.public.entries = entries;
        // Drop any old scheduler session, including unconsumed permits.
        // The new listing follows the same snapshot and eligibility checks.
        state.revoke_farm(&project);
        self.bump(&project);
        self.retry_public_contact(state, &project)?;
        Ok(json!({"listing":id,"project":project,"awaiting_verified_snapshot":true}))
    }

    pub(crate) fn public_expiry(&self, p: &str) -> Option<u64> {
        self.state.lock().farm.public.deadline_for(p)
    }

    pub(in crate::farm) fn check_public_job(
        &self,
        state: &Inner,
        v: &View,
        job: &Job,
    ) -> Result<()> {
        let queue = &state.farm;
        if !queue.public.entries.contains_key(&v.project) {
            return Ok(());
        }
        ensure!(
            queue.accepts(v, job) && state.focus.policy.projects.includes(&v.project),
            "outside the active public assignment"
        );
        let (owner, entry) = queue
            .public
            .active(&v.project, now())
            .context("public listing stopped")?;
        let profile = self.check_public_policy(state, owner)?;
        let s = &state.settings;
        let b = &s.bindings[&owner.rules.binding];
        let a = s
            .projects
            .get(&v.project)
            .context("public assignment withdrawn")?;
        ensure!(
            self.db.charter(&v.project)?.head() == entry.listing.value.policy
                && self.db.pending(&v.project)? == 0
                && digest(a) == digest(&assignment(v, b))
                && workflow::registered(v, a, b, &owner.worker)
                    .is_some_and(|worker| worker.profile == profile),
            "public enrollment changed"
        );
        Ok(())
    }

    // Installation is serialized with cancellation, claims and local
    // controls. Scope is rechecked after asynchronous snapshot verification.
    pub(super) async fn enroll_public(&self, project: &str) -> Result<()> {
        let (listing, limit) = {
            let state = self.state.lock();
            let (owner, entry) = state
                .farm
                .public
                .active(project, now())
                .context("inactive listing")?;
            ensure!(
                !entry.enrolled
                    && (state.settings.projects.contains_key(project)
                        == !entry.previous.is_empty()),
                "already assigned"
            );
            self.check_public_policy(&state, owner)?;
            (entry.listing.clone(), owner.rules.max_snapshot_mib)
        };
        let l = &listing.value;
        let v = self.access(project)?;
        l.source(&v, limit)?;
        ensure!(
            self.db.pending(project)? == 0 && workflow::Inputs::local(&self.db, &v)?.snapshot(&v),
            "waiting for the signed project snapshot"
        );
        let tree = self
            .assemble_tree(&v, None, u64::from(limit) * 1_048_576)
            .await?;
        let repo = &v.spec.repos[0];
        ensure!(
            tree.files.values().all(|f| !f.executable)
                && repo
                    .writable
                    .iter()
                    .all(|p| tree.files.contains_key(&format!("{}/{p}", repo.name))),
            "public work requires existing, non-executable source files"
        );

        let mut state = self.state.lock();
        let at = now();
        let (authority, entry) = state
            .farm
            .public
            .active(project, at)
            .context("public offer ended")?;
        ensure!(
            !entry.enrolled
                && listing.hash() == entry.listing.hash()
                && state.settings.projects.contains_key(project) == !entry.previous.is_empty()
                && !state
                    .jobs
                    .values()
                    .any(|j| j.binding_id() == Some(authority.rules.binding.as_str()))
                && state.focus.policy.projects.includes(project)
                && !state.testing_hardware()
                && state.installation.is_none()
                && self.db.pending(project)? == 0,
            "public work is unavailable"
        );
        let owner = authority.clone();
        let profile = self.check_public_policy(&state, &owner)?;
        let ch = self.db.charter(project)?;
        l.charter(&ch, at)?;
        let v = self.access(project)?;
        l.source(&v, limit)?;
        ensure!(
            v.epoch == entry.epoch
                && (entry.previous.is_empty() || reusable(&state, &v, &owner))
                && v.state(&v.tasks[&l.task], at) == State::Ready
                && v.attempts.values().all(|a| a.task != l.task)
                && !incarnation::Registry::load(&self.db)?.retired(&owner.worker),
            "public task already started or worker unavailable"
        );
        let mut settings = state.settings.clone();
        settings
            .vm
            .as_ref()
            .context("missing guest")?
            .require_compatible(&v.spec)?;
        let binding = &owner.rules.binding;
        let b = settings
            .bindings
            .get_mut(binding)
            .context("model withdrawn")?;
        b.projects.insert(project.to_owned());
        let a = assignment(&v, b);
        let worker = prompts::agent(&a.scoped(b), &owner.device, profile.clone())?;
        ensure!(
            worker.id() == owner.worker
                && v.tasks[&l.task].work.can_implement(&worker.capabilities),
            "worker cannot implement the selected task"
        );
        let adapter = providers::login::adapter(&self.db, b)?;
        settings.projects.insert(project.to_owned(), a);
        settings.check_binding(&settings.bindings[binding], &v.spec)?;
        settings.validate_change(&self.db, Some(&state.settings))?;
        ensure!(
            state.fresh_reading(at) && self.db.compute_available()?,
            "waiting for authorized capacity"
        );
        let task = &v.tasks[&l.task];
        let capacity = workflow::capacity(
            &self.db,
            &v,
            &settings,
            &state.health,
            &settings.bindings[binding],
            workflow::directed(task.priority),
            true,
        );
        kithrail_scheduler::eligible(&capacity, &worker, task)
            .map_err(|why| anyhow::anyhow!("public assignment is waiting for {why}"))?;

        // Only the approved public identity is copied. Never read a profile,
        // instructions, or code out of a different project.
        if v.agents.get(&owner.worker) != Some(&worker) {
            self.db.append_from_local(
                project,
                &workflow::profile_key(&owner.worker),
                Action::Profile { agent: worker },
                |view, saved: Profile| {
                    ensure!(
                        view.epoch == entry.epoch && l.matches(view) && saved == profile,
                        "profile or listing changed"
                    );
                    Ok(())
                },
            )?;
        }

        let mut next = state.farm.clone();
        next.public.entries.get_mut(project).unwrap().enrolled = true;
        next.public.consent.clock = at;
        next.revision += 1;
        let mut changes = vec![
            ("settings", json!(&settings)),
            (ENABLED, json!(&next.public.consent)),
            (RECORDS, json!(&next.public.entries)),
        ];
        let _wallet = owner
            .pairing
            .as_ref()
            .map(|_| self.reward_gate.try_lock().context("wallet state changing"))
            .transpose()?;
        if l.scheduler.is_some() {
            let key = target(project, &l.objective);
            next.check_time(at)?;
            ensure!(
                next.conditions.holds.len() < MAX_PENDING
                    && !next.conditions.holds.contains_key(&key)
                    && !next.active.contains_key(&key),
                "existing conditions must remain in force"
            );
            next.conditions.clock = at;
            next.conditions.holds.insert(
                key,
                Hold {
                    project: project.into(),
                    objective: l.objective.clone(),
                    mode: l.mode,
                    revision: Some(digest(&(
                        "public-task-hold/v1",
                        entry.consent.as_str(),
                        listing.hash(),
                    ))),
                },
            );
            changes.push((KEY, json!(&next.conditions)));
        }
        if let Some(pairing) = &owner.pairing {
            if entry.previous.is_empty() {
                changes.push(self.public_registration(project, &owner.worker, pairing)?);
            } else {
                // Never reactivate a registration withdrawn in the meantime.
                self.farm_activation(project, &owner.worker, &v.contribution_scope())?;
            }
        }
        self.db.set_local_batch(&changes)?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        state.settings = settings;
        state.adapters.insert(binding.clone(), Arc::new(adapter));
        state.farm = next;
        self.bump(project);
        Ok(())
    }

    // Recheck the signed public policy before exposing even a local health
    // report or handling cancellation. Submit still verifies the permit,
    // listing, agreement, resource limits and receipt in the ordinary path.
    pub(in crate::farm) fn check_public_watcher(
        &self,
        state: &Inner,
        view: &View,
        signer: &str,
        mode: Mode,
        at: u64,
    ) -> Result<()> {
        let public = &state.farm.public;
        let p = &view.project;
        if !public.entries.contains_key(p) {
            return Ok(());
        }
        let (owner, entry) = public.active(p, at).context("public assignment stopped")?;
        let listing = &entry.listing.value;
        ensure!(
            owner.rules.watch_permits
                && owner.rules.mode == mode
                && owner.rules.scheduler.as_deref() == Some(signer)
                && owner.pairing.is_some() == matches!(mode, Mode::Reward | Mode::Funded)
                && listing.mode == mode
                && listing.scheduler.as_deref() == Some(signer)
                && entry.enrolled
                && view.epoch == entry.epoch
                && listing.matches(view)
                && self.db.pending(p)? == 0
                && state
                    .farm
                    .conditions
                    .holds
                    .get(&target(p, &listing.objective))
                    .is_some_and(|hold| hold.mode == mode),
            "automatic permits require a current, owner-approved scheduled public assignment"
        );
        self.check_public_policy(state, owner)?;
        listing.charter(&self.db.charter(p)?, at)
    }

    pub(super) fn restore_public_scheduler(&self, project: &str) -> Result<()> {
        let mut state = self.state.lock();
        let at = now();
        if state.farm.grants.contains_key(project) {
            return Ok(());
        }
        let (owner, entry) = state
            .farm
            .public
            .active(project, at)
            .context("public listing expired")?;
        self.check_public_policy(&state, owner)?;
        let l = &entry.listing.value;
        let Some(signer) = l.scheduler.clone() else {
            return Ok(());
        };
        let remaining = l.expires_at - at;
        let choice = Choice {
            project: project.into(),
            signer,
            mode: l.mode,
            hours: remaining.div_ceil(3600) as u16,
            watch: owner.rules.watch_permits,
        };
        let view = self.check_scheduler(&state, &choice, at)?;
        if choice.watch {
            self.watch_allowed(&state, &view, &choice.signer, choice.mode, at)?;
        }
        ensure!(
            entry.enrolled
                && view.epoch == entry.epoch
                && l.matches(&view)
                && state
                    .farm
                    .conditions
                    .holds
                    .get(&target(project, &l.objective))
                    .is_some_and(|h| h.mode == l.mode),
            "incomplete public enrollment"
        );
        let _reward = if matches!(l.mode, Mode::Reward | Mode::Funded) {
            let gate = self
                .reward_gate
                .try_lock()
                .context("wallet state changing")?;
            self.farm_activation(project, &owner.worker, &view.contribution_scope())?;
            Some(gate)
        } else {
            None
        };
        let scope = self.public_scheduler_scope(&view, l.mode)?;
        // A restart creates a new short-lived grant and a private folder.
        // Only the owner's opt-in survives, never an inbox or a permit.
        let inbox = choice
            .watch
            .then(|| self.new_inbox(&mut state, &id()))
            .transpose()?;
        state.install_scheduler(choice, Some(scope), inbox, at);
        if let Some(g) = state.farm.grants.get_mut(project) {
            g.expires_at = at + remaining;
            g.deadline = Instant::now() + Duration::from_secs(remaining);
        }
        self.bump(project);
        Ok(())
    }

    pub(super) fn scan_public(&self, policy: &Signed<Authority>) -> Result<()> {
        let dir = self.home.join(folder(policy));
        files::directory(&dir)?;
        // Recovery does not depend on the original file still existing.
        // Retry each incomplete contact independently, never allowing a
        // stale one to pause other projects or consume their intake slots.
        let consent = policy.hash();
        let mut known = Map::new();
        let mut pending = Vec::new();
        {
            let state = self.state.lock();
            let public = &state.farm.public;
            let at = now();
            if public
                .policy(at)
                .is_none_or(|current| current.hash() != consent)
            {
                return Ok(());
            }
            for (project, entry) in &public.entries {
                let eligible = self.peer.is_some()
                    && entry.consent == consent
                    && !entry.revoked
                    && at < entry.listing.value.expires_at;
                if eligible && matches!(entry.contact, Contact::Pending(_)) {
                    pending.push(project.clone());
                }
                let missing =
                    eligible && !entry.enrolled && matches!(entry.contact, Contact::Missing);
                known.insert(entry.listing.hash(), missing);
                for old in &entry.previous {
                    known.insert(old.listing.clone(), false);
                }
            }
        }
        for project in pending {
            let _ = self.retry_public_contact(&mut self.state.lock(), &project);
        }
        let mut accepted = 0usize;
        for (n, item) in std::fs::read_dir(&dir)?.enumerate() {
            ensure!(n < 256, "public inbox limit reached");
            let item = item?;
            let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(key) = name.strip_suffix(".offer.json").filter(|k| hash(k)) else {
                continue;
            };
            if !item.file_type()?.is_file() {
                continue;
            }
            if known.get(key) == Some(&false) {
                continue;
            }
            let Ok(data) = files::private_input(&item.path(), DELIVERY_LIMIT) else {
                continue;
            };
            let Ok(packet) = serde_json::from_slice::<Delivery>(&data) else {
                continue;
            };
            if packet.listing.hash() != key || (known.contains_key(key) && packet.ticket.is_none())
            {
                continue;
            }
            let mut state = self.state.lock();
            if state
                .farm
                .public
                .policy(now())
                .is_none_or(|p| p.hash() != consent)
            {
                break;
            }
            if self
                .receive_public(&mut state, packet)
                .is_ok_and(|r| r["duplicate"] != true)
            {
                accepted += 1;
                if accepted >= 4 {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(crate) async fn watch_public(self: Arc<Self>) {
        loop {
            tokio::select! {
                _=self.stop.cancelled()=>return,
                _=tokio::time::sleep(Duration::from_secs(3))=>{}
            }
            let Some(policy) = self.state.lock().farm.public.policy(now()).cloned() else {
                continue;
            };
            let rt = self.clone();
            if !matches!(
                tokio::task::spawn_blocking(move || rt.scan_public(&policy)).await,
                Ok(Ok(()))
            ) {
                let _ = self.state.lock().pause_public(&self.db);
                self.activity(
                    "",
                    "Public task pickup paused. Check private inbox permissions and limits.",
                    true,
                );
                continue;
            }
            let work = {
                let state = self.state.lock();
                let public = &state.farm.public;
                public
                    .entries
                    .keys()
                    .filter_map(|p| {
                        public.active(p, now()).map(|(_, e)| {
                            (p.clone(), e.enrolled, e.listing.value.scheduler.is_some())
                        })
                    })
                    .collect::<Vec<_>>()
            };
            for (p, enrolled, scheduled) in work {
                if self.stop.is_cancelled() {
                    return;
                }
                if !enrolled && self.enroll_public(&p).await.is_err() {
                    continue;
                }
                if scheduled {
                    let _ = self.restore_public_scheduler(&p);
                }
            }
        }
    }
}
