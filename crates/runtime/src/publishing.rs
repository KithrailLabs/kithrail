//! Publisher designation belongs to the policy signer. The publisher's own
//! local, expiring enrollment and installation credential are separate grants.
use super::*;
use kithrail_publisher::{Enrollment, GitHub};

pub(super) struct LocalPublisher<'a> {
    enrolled: bool,
    local: Option<&'a Enrollment>,
    pub(super) valid: bool,
}

/// Check only this device's local authority. A signed designation does not
/// tell other peers whether its publisher still has a usable grant.
pub(super) fn local_publisher<'a>(
    node: &str,
    view: &View,
    policy: &Policy,
    settings: &'a Settings,
) -> LocalPublisher<'a> {
    let assignment = settings.projects.get(&view.project);
    let enrolled = assignment.is_some_and(|a| a.covers(view));
    LocalPublisher {
        enrolled,
        local: assignment.and_then(|a| a.publication.as_ref()),
        valid: assignment
            .and_then(|a| a.publisher(view))
            .is_some_and(|e| enrolled && e.check(node, view, policy).is_ok()),
    }
}

impl Runtime {
    pub(crate) fn publication_info(
        &self,
        view: &View,
        policy: &Policy,
        settings: &Settings,
    ) -> Value {
        let node = self.db.identity().id();
        let here = policy.publisher == node;
        let LocalPublisher {
            enrolled,
            local,
            valid,
        } = local_publisher(&node, view, policy, settings);
        let outstanding = view.publishing().map(|c| {
            // A cancellation or a revised objective can leave the old votes
            // intact. Match the publisher's task gate even if those votes
            // still rank this candidate first. Keep the journal for recovery.
            let current = view.tasks.get(&c.task).is_some_and(|task| {
                view.state(task, now()) == State::Integration
                    && view.winner(&c.task).is_some_and(|w| w.id == c.id)
            });
            json!({
                "id":c.id,"merged":c.staged.values().filter(|s|s.merge.is_some()).count(),
                "repositories":c.changes.len(),"staged":c.staged.len(),
                "stale":c.epoch!=view.epoch || !current
            })
        });
        // Distinguish an approved policy from a usable publication route.
        // Only the designated device can inspect its local enrollment. Never
        // infer that a remote peer has credentials or that live checks pass.
        let (mode, label, detail) = if outstanding
            .as_ref()
            .is_some_and(|entry| entry["stale"] == true)
        {
            (
                "reconcile",
                "Check publication",
                "Reconcile the staged changes and current branch tips before publishing more work.",
            )
        } else if !view.spec.publish {
            (
                "proposal",
                "Proposals only",
                "Commit approved patches through your normal workflow and verify the commits in Reviews. Automatic merges require an updated project specification, owner policy and publisher enrollment.",
            )
        } else if !policy.allow_publish {
            (
                "policy",
                "Owner approval needed",
                "The owner must authorize the designated publisher in the signed project policy before it can merge reviewed changes.",
            )
        } else if view.paused {
            (
                "paused",
                "Publication paused",
                "The project is paused. Review outstanding changes before resuming.",
            )
        } else if !here {
            (
                "delegated",
                "Peer publisher",
                "The designated peer checks its own GitHub App grant and repository protections. Confirm progress through signed publication receipts.",
            )
        } else if !enrolled {
            (
                "scope",
                "Review project access",
                "Review and enroll the current project specification on this publisher before inspecting a GitHub App grant.",
            )
        } else if !valid {
            (
                "grant",
                "Publisher setup needed",
                "Inspect the repository permissions, branch protections and GitHub App enrollment on this computer. A current local grant is required to merge.",
            )
        } else if !settings.contribution.enabled {
            (
                "paused",
                "Publication paused",
                "Contributions on the publisher are paused. Resume local work when ready.",
            )
        } else {
            (
                "enrolled",
                "Publisher enrolled",
                "Approved changes go to the local publisher. Each merge still needs up-to-date evidence, a matching branch and passing repository checks.",
            )
        };
        json!({"publisher":policy.publisher,"project":view.project,"owner":policy.owner,"node":node,
            "route":{"mode":mode,"label":label,"detail":detail},
            "spec":digest(&view.spec),"state":view.publisher_state(policy),"epoch":view.epoch,
            "project_enabled":view.spec.publish,"policy_enabled":policy.allow_publish,
            "paused":view.paused,"designated_here":here,"enrolled":enrolled,"local":local,
            "local_valid":valid,"dispatch_enabled":settings.contribution.enabled,
            "outstanding":outstanding,"branches":view.spec.repos.iter().map(|r|json!({
                "name":r.name,"remote":r.remote,"branch":r.branch,"revision":r.revision
            })).collect::<Vec<_>>()})
    }
    /// Change only the project’s publication preference. A preference alone
    /// cannot sign an owner policy, transfer authority or restore a local key.
    pub(crate) fn publication_mode(
        &self,
        project: &str,
        expected: &str,
        enabled: bool,
    ) -> Result<Value> {
        {
            let state = self.state.lock();
            ensure!(
                state
                    .settings
                    .projects
                    .get(project)
                    .is_none_or(|a| a.publication.is_none()),
                "withdraw the local publication grant first"
            );
            self.db.set_publication_mode(project, expected, enabled)?;
        }
        self.interrupt_obsolete(project);
        self.bump(project);
        let v = self.access(project)?;
        Ok(self.publication_info(&v, self.db.charter(project)?.current(), &self.settings()))
    }

    pub(crate) fn change_publisher(
        &self,
        project: &str,
        state: &str,
        publisher: Id,
        enabled: bool,
        previous_access_removed: bool,
    ) -> Result<Value> {
        let view = self.access(project)?;
        let charter = self.db.charter(project)?;
        let policy = charter.current();
        ensure!(
            policy.owner == self.db.identity().id(),
            "the project owner must sign publisher changes"
        );
        ensure!(
            view.publisher_state(policy) == state,
            "inspect the current publisher policy and repository revisions again"
        );
        let moving = policy.publisher != publisher;
        ensure!(
            moving || policy.allow_publish != enabled,
            "publisher policy unchanged"
        );
        let active_term = charter
            .chain
            .iter()
            .rev()
            .take_while(|revision| revision.value.publisher == policy.publisher);
        ensure!(
            !moving
                || previous_access_removed
                || !active_term
                    .clone()
                    .any(|revision| revision.value.allow_publish),
            "remove the previous publisher's installation credentials before transferring publication"
        );
        if moving || enabled {
            ensure!(
                view.publishing().is_none() && self.db.pending(project)? == 0,
                "resolve pending records and outstanding publication before changing the designated publisher"
            );
        }
        if enabled {
            ensure!(
                view.spec.publish && !view.spec.repos.is_empty() && !view.spec.checks.is_empty(),
                "enable repository publication and mandatory checks in the approved project specification first"
            );
        }
        let signed = self
            .db
            .designate_publisher(project, state, publisher, enabled)?;
        self.interrupt_obsolete(project);
        self.bump(project);
        Ok(self.publication_info(&self.db.view(project)?, signed.current(), &self.settings()))
    }
    /// Read only the project's pinned repositories. Discovery never elects a
    /// publisher, changes the signed policy, or installs a local grant.
    pub(crate) async fn discover_publisher(
        &self,
        project: &str,
        expected: &str,
        app: kithrail_publisher::Discovery,
    ) -> Result<Value> {
        let view = self.access(project)?;
        let charter = self.db.charter(project)?;
        let policy = charter.current();
        let node = self.db.identity().id();
        ensure!(
            view.publisher_state(policy) == expected,
            "publication settings changed. Review the current targets"
        );
        let current = {
            let state = self.state.lock();
            ensure!(
                state
                    .settings
                    .projects
                    .get(project)
                    .is_some_and(|a| a.covers(&view))
                    && self.db.pending(project)? == 0,
                "enroll the current project inputs and wait for synchronization"
            );
            state.configuration.child_token()
        };
        let enrollment = tokio::select! {
            biased;
            _=current.cancelled()=>bail!("local settings changed during discovery"),
            result=GitHub::discover(app,&node,&view,policy)=>result?,
        };
        // The second read uses repository IDs. It rechecks identity,
        // audience, branch protection, source Apps and current revisions.
        let data = tokio::select! {
            biased;
            _=current.cancelled()=>bail!("local settings changed during discovery"),
            result=self.inspect_publisher(enrollment,None)=>result?,
        };
        ensure!(
            !current.is_cancelled()
                && self
                    .access(project)?
                    .publisher_state(self.db.charter(project)?.current())
                    == expected
                && self.db.pending(project)? == 0,
            "publication settings changed. Review the current targets"
        );
        Ok(data)
    }

    pub(crate) async fn inspect_publisher(
        &self,
        enrollment: Enrollment,
        approval: Option<&str>,
    ) -> Result<Value> {
        let project = &enrollment.project;
        let view = self.access(project)?;
        let charter = self.db.charter(project)?;
        let node = self.db.identity().id();
        let p = charter.current();
        let (mut config, token) = {
            let state = self.state.lock();
            (state.settings.clone(), state.configuration.child_token())
        };
        let assignment = config
            .projects
            .get_mut(project)
            .context("enroll the approved project inputs first")?;
        ensure!(
            assignment.covers(&view) && self.db.pending(project)? == 0,
            "update local scope and wait for project synchronization"
        );
        enrollment.check_scope(&node, &view, p)?;
        let state = view.publisher_state(p);
        if approval.is_some() {
            enrollment.check(&node, &view, p)?;
        }
        let inspected = tokio::select! {
            biased;
            _=token.cancelled()=>bail!("local settings changed during inspection"),
            result=GitHub::inspect_setup(&enrollment,&view.spec,view.publishing())=>result?,
        };
        let expected = digest(&(
            "publisher enrollment/v2",
            &state,
            &enrollment,
            &assignment,
            &inspected,
        ));
        ensure!(
            approval.is_none_or(|s| s == expected),
            "inspect the publisher scope and current remote revisions again before enabling it"
        );
        let current = self.access(project)?;
        let charter = self.db.charter(project)?;
        ensure!(
            current.publisher_state(charter.current()) == state
                && self.db.pending(project)? == 0
                && !token.is_cancelled(),
            "project changed during inspection"
        );
        let eligible = enrollment.check(&node, &current, charter.current()).is_ok();
        if approval.is_some() {
            ensure!(eligible, "publisher grant expired or project paused");
            assignment.publication = Some(enrollment.clone());
            assignment.publication_epoch = Some(current.epoch);
            self.apply_settings(config, Some(&token))?;
        }
        Ok(
            json!({"verified":true,"read_only_inspection":true,"installed":approval.is_some(),
            "eligible":eligible,"approval":if eligible && approval.is_none(){Some(expected)}else{None},
            "scope":enrollment,"revisions":current.spec.revisions(),"remote_revisions":inspected}),
        )
    }

    /// Always allow local withdrawal, including after expiry or revocation.
    pub(crate) fn withdraw_publisher(&self, project: &str) -> Result<Value> {
        let mut state = self.state.lock();
        let mut config = state.settings.clone();
        let a = config
            .projects
            .get_mut(project)
            .context("no local project authorization")?;
        ensure!(
            a.publication.take().is_some(),
            "no local publisher authorization"
        );
        a.publication_epoch = None;
        self.db.set_local("settings", &config)?;
        state.configuration.cancel();
        state.configuration = CancellationToken::new();
        state.settings = config;
        for j in state
            .jobs
            .values()
            .filter(|j| j.project == project && matches!(j.op, Operation::Publish { .. }))
        {
            j.token.cancel();
        }
        drop(state);
        self.bump(project);
        Ok(json!({"project":project,"withdrawn":true,"credential_deleted":false}))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[tokio::test]
    async fn changing_project_mode_never_authorizes_github_or_reuses_a_stale_review() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let who = kithrail_identity::Identity::generate();
        let db = Store::open(root.path().join("data"), who.clone())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let mut spec = kithrail_project::example()?.0;
        let project = db.create(spec.clone())?;
        let state = || -> Result<Id> {
            Ok(db
                .view(&project)?
                .publisher_state(db.charter(&project)?.current()))
        };
        let before = state()?;
        assert!(
            rt.change_publisher(&project, &before, who.id(), true, false)
                .is_err()
        );
        let preview = rt.publication_mode(&project, &before, true)?;
        spec.publish = true;
        assert_eq!(db.view(&project)?.spec, spec);
        assert_eq!(preview["project_enabled"], true);
        assert_eq!(preview["policy_enabled"], false);
        assert_eq!(preview["local_valid"], false);
        assert!(rt.publication_mode(&project, &before, false).is_err());
        let current = state()?;
        let signed = rt.change_publisher(&project, &current, who.id(), true, false)?;
        assert_eq!(signed["policy_enabled"], true);
        assert_eq!(signed["local_valid"], false);
        assert!(rt.publication_mode(&project, &state()?, false).is_err());
        rt.change_publisher(&project, &state()?, who.id(), false, false)?;
        assert!(rt.publication_mode(&project, &current, false).is_err());
        rt.publication_mode(&project, &state()?, false)?;
        assert!(!db.view(&project)?.spec.publish);
        assert!(rt.publication_mode(&project, &state()?, false).is_err());
        Ok(())
    }

    pub(crate) fn enrolled(view: &View, node: Id) -> Assignment {
        let mut a = Assignment::new(view.spec.clone());
        a.replicated_input = true;
        a.publication = Some(Enrollment {
            app_id: 2,
            installation_id: 3,
            project: view.project.clone(),
            node,
            expires: now() + 600,
            repositories: Map::from([(
                "demo".into(),
                kithrail_publisher::Protection {
                    remote: "local/demo".into(),
                    branch: "main".into(),
                    repository_id: 4,
                    visibility: kithrail_publisher::Visibility::Private,
                    checks: Map::from([("test".into(), 5)]),
                },
            )]),
        });
        a.publication_epoch = Some(view.epoch);
        a
    }

    // Drive the signed projection up to an open pull request. This test
    // needs no provider, GitHub client, running dispatcher or real grant.
    fn stage_reviewed_change(db: &Store, project: &str) -> Result<(Id, Id)> {
        let emit = |action| db.append(project, action);
        let spec = db.view(project)?.spec;
        let title = "Keep the destination visible while boarding";
        let objective = id();
        emit(Action::Goal {
            id: objective.clone(),
            revision: 1,
            title: title.into(),
            priority: Priority::Directed,
            goal: Goal {
                persistent: true,
                target: None,
            },
        })?;
        let tasks = prompts::issue_plan(title, &prompts::rules(title), &spec)?;
        let task = task_id(&objective, 1, &tasks[0].key);
        emit(Action::Plan {
            objective,
            revision: 1,
            tasks,
        })?;
        let mut agents = Vec::new();
        for n in 0..3 {
            let agent = Agent {
                node: db.identity().id(),
                generation: None,
                provider: "local".into(),
                model: format!("fixture-{n}"),
                family: "fixture".into(),
                weight_license: None,
                context: 8192,
                capabilities: ["implement".into(), "review".into()].into(),
                profile: Profile {
                    personality: None,
                    name: "Fixture Worker".into(),
                    presentation: "neutral".into(),
                    avatar: Avatar::default(),
                },
            };
            agents.push(agent.id());
            emit(Action::Profile { agent })?;
        }
        let attempt = id();
        emit(Action::Claim {
            task: task.clone(),
            agent: agents[0].clone(),
            attempt: attempt.clone(),
            score: 10_000,
            until: now() + 300,
            basis: None,
        })?;
        emit(Action::Start {
            attempt: attempt.clone(),
        })?;
        emit(Action::Submit {
            attempt: attempt.clone(),
            artifact: digest("boarding edit"),
            changes: ["demo".into()].into(),
            coauthors: Default::default(),
            usage: Usage::default(),
            rebased_from: None,
        })?;
        let candidate = db.view(project)?.attempts[&attempt].result.clone().unwrap();
        let checks = |who: &str| {
            vec![Finding {
                check: "boarding".into(),
                passed: true,
                proof: digest(&("check", who)),
                failure: None,
            }]
        };
        emit(Action::Validate {
            candidate: candidate.clone(),
            checks: checks("validator"),
        })?;
        for reviewer in &agents[1..] {
            emit(Action::Review {
                candidate: candidate.clone(),
                reviewer: reviewer.clone(),
                approve: true,
                blocking: false,
                evidence: "The boarding display retained the destination on arrival.".into(),
                reruns: checks(reviewer),
                suggestion: None,
            })?;
        }
        emit(Action::Publication {
            candidate: candidate.clone(),
            stage: Stage {
                repo: "demo".into(),
                base: spec.repos[0].revision.clone(),
                head: "e".repeat(40),
                pr: 17,
                merge: None,
            },
        })?;
        Ok((task, candidate))
    }

    #[test]
    fn recap_reopens_on_publisher_withdrawal_or_expiry_until_reenrollment() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = |name| {
            Store::open(
                root.path().join(name),
                kithrail_identity::Identity::generate(),
            )
        };
        let db = store("publisher")?;
        let peer = store("peer")?;
        let mut spec = kithrail_project::example()?.0;
        spec.publish = true;
        let project = db.create(spec)?;
        db.change_policy(&project, |policy| policy.allow_publish = true)?;
        let grant = Grant {
            device: peer.identity().device(),
            role: Role::Contributor,
            trusted: false,
            expires: 0,
        };
        peer.join(&db.identity().id(), &db.invite(&project, grant, 600)?)?;
        let (_, candidate) = stage_reviewed_change(&db, &project)?;
        let records = db.record_ids(&project)?;
        let rt = Runtime::new(db.clone(), root.path().join("owner"), None)?;
        let enroll = || -> Result<()> {
            let mut config = rt.settings();
            config.contribution.enabled = true;
            config.projects.insert(
                project.clone(),
                enrolled(&db.view(&project)?, db.identity().id()),
            );
            rt.apply_settings(config, None)
        };
        let acknowledge = |route: &str, phase: &str, attention: bool| -> Result<()> {
            let status = rt.publication_info(
                &db.view(&project)?,
                db.charter(&project)?.current(),
                &rt.settings(),
            );
            assert_eq!(status["route"]["mode"], route);
            let page = rt.recap(None, false, None, None)?;
            assert_eq!(page["changed"], 1);
            let row = &page["items"][0];
            assert_eq!(row["candidate"], candidate);
            assert_eq!(row["phase"], phase);
            assert_eq!(row["attention"], attention);
            rt.recap(None, false, None, page["revision"].as_str())?;
            assert_eq!(rt.recap(None, false, None, None)?["changed"], 0);
            Ok(())
        };
        acknowledge("scope", "publisher_hold", true)?;
        enroll()?;
        acknowledge("enrolled", "integrating", false)?;
        rt.withdraw_publisher(&project)?;
        acknowledge("grant", "publisher_hold", true)?;
        enroll()?;
        acknowledge("enrolled", "integrating", false)?;
        // Model the passage of time without a signed event or a dashboard bump.
        {
            let mut state = rt.state.lock();
            let a = state.settings.projects.get_mut(&project).unwrap();
            a.publication.as_mut().unwrap().expires = now() - 1;
        }
        acknowledge("grant", "publisher_hold", true)?;
        peer.ingest(&project, &db.records(&project, &records)?)?;
        let other = Runtime::new(peer, root.path().join("observer"), None)?;
        let page = other.recap(None, false, None, None)?;
        assert_eq!(page["items"][0]["phase"], "integrating");
        assert_eq!(page["attention"], 0);
        enroll()?;
        acknowledge("enrolled", "integrating", false)?;
        assert_eq!(db.record_ids(&project)?, records);
        Ok(())
    }

    #[tokio::test]
    async fn cancelled_or_superseded_stages_require_reconciliation_after_replay() -> Result<()> {
        let root = tempfile::tempdir()?;
        let db = Store::open(
            root.path().join("data"),
            kithrail_identity::Identity::generate(),
        )?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        for stopped in [State::Cancelled, State::Superseded] {
            let mut spec = kithrail_project::example()?.0;
            spec.publish = true;
            let project = db.create(spec)?;
            db.change_policy(&project, |policy| policy.allow_publish = true)?;
            let (task, candidate) = stage_reviewed_change(&db, &project)?;
            let staged = db.view(&project)?;
            assert_eq!(
                staged.state(&staged.tasks[&task], now()),
                State::Integration
            );
            {
                let mut state = rt.state.lock();
                state.settings.contribution.enabled = true;
                state
                    .settings
                    .projects
                    .insert(project.clone(), enrolled(&staged, db.identity().id()));
            }
            let status = || Control::Publisher {
                project: project.clone(),
            };
            let before = rt.control(status()).await?;
            assert_eq!(before["route"]["mode"], "enrolled");
            assert_eq!(before["outstanding"]["id"], candidate);
            assert_eq!(before["outstanding"]["stale"], false);
            let interrupt = if stopped == State::Cancelled {
                Control::Cancel {
                    project: project.clone(),
                    task: task.clone(),
                    round: 0,
                }
            } else {
                Control::Steer {
                    project: project.clone(),
                    objective: staged.tasks[&task].objective.clone(),
                    revision: 1,
                    title: "Also show the final platform during boarding".into(),
                    goal: None,
                }
            };
            rt.control(interrupt).await?;
            db.rebuild(&project)?;
            let after = rt.control(status()).await?;
            assert_eq!(after["route"]["mode"], "reconcile");
            assert_eq!(after["outstanding"]["stale"], true);
            assert_eq!(after["outstanding"]["id"], candidate);
            assert_eq!(after["local_valid"], true);
            assert_eq!(after["local"], before["local"]);
            let replay = db.view(&project)?;
            assert_eq!(replay.state(&replay.tasks[&task], now()), stopped);
            let held = replay.publishing().unwrap();
            assert_eq!(held.id, candidate);
            assert_eq!(digest(held), digest(&staged.candidates[&candidate]));
            assert!(held.receipts.is_empty() && replay.publication_order.is_empty());

            // Withdrawal stops writes. Saving an identical spec cannot clear
            // the hold. Only an explicit owner edit after checking the branch
            // tips moves the project on, without recording an invented merge.
            rt.control(Control::Pause {
                project: Some(project.clone()),
                paused: true,
            })
            .await?;
            rt.control(Control::WithdrawPublisher {
                project: project.clone(),
            })
            .await?;
            let update = |spec| Control::UpdateProject {
                project: project.clone(),
                expected: digest(&replay.spec),
                spec,
            };
            let records = db.record_ids(&project)?;
            rt.control(update(replay.spec.clone())).await?;
            assert_eq!(db.record_ids(&project)?, records);
            db.rebuild(&project)?;
            let paused = rt.control(status()).await?;
            assert_eq!(paused["route"]["mode"], "reconcile");
            assert_eq!(paused["outstanding"], after["outstanding"]);
            let mut revised = replay.spec.clone();
            if stopped == State::Cancelled {
                revised
                    .vision
                    .push_str(" The original display change was withdrawn.");
            } else {
                revised.repos[0].revision = "d".repeat(40);
            }
            rt.control(update(revised)).await?;
            db.rebuild(&project)?;
            let cleared = rt.control(status()).await?;
            assert!(cleared["outstanding"].is_null() && cleared["local"].is_null());
            assert_eq!(cleared["route"]["mode"], "paused");
            assert_eq!(cleared["enrolled"], false);
            let current = db.view(&project)?;
            assert_eq!(digest(&current.candidates[&candidate]), digest(held));
            assert!(current.publication_order.is_empty());
        }
        Ok(())
    }

    #[tokio::test]
    async fn local_publisher_opt_in_never_survives_redesignation() -> Result<()> {
        let root = tempfile::tempdir()?;
        let who = kithrail_identity::Identity::generate();
        let db = Store::open(root.path().join("data"), who.clone())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let mut spec = kithrail_project::example()?.0;
        spec.publish = true;
        let p = db.create(spec)?;
        let sign = |enabled| -> Result<()> {
            let state = db.view(&p)?.publisher_state(db.charter(&p)?.current());
            db.designate_publisher(&p, &state, who.id(), enabled)?;
            Ok(())
        };
        sign(true)?;
        let config = Settings {
            projects: Map::from([(p.clone(), enrolled(&db.view(&p)?, who.id()))]),
            ..Default::default()
        };
        assert!(
            rt.configure(config.clone())
                .unwrap_err()
                .to_string()
                .contains("separately")
        );
        // Only the dedicated inspected enrollment route installs this grant.
        rt.apply_settings(config, None)?;
        let valid = || -> Result<bool> {
            Ok(
                rt.publication_info(&db.view(&p)?, db.charter(&p)?.current(), &rt.settings())["local_valid"]
                    == true,
            )
        };
        let route = |settings: Settings| -> Result<Value> {
            Ok(rt.publication_info(&db.view(&p)?, db.charter(&p)?.current(), &settings)["route"]["mode"].clone())
        };
        assert!(valid()?);
        let mut preview = rt.settings();
        preview.contribution.enabled = false;
        assert_eq!(route(preview.clone())?, "paused");
        preview.contribution.enabled = true;
        assert_eq!(route(preview.clone())?, "enrolled");
        preview.projects.get_mut(&p).unwrap().publication = None;
        assert_eq!(route(preview.clone())?, "grant");
        preview.projects.clear();
        assert_eq!(route(preview)?, "scope");
        sign(false)?;
        assert!(!valid()?);
        assert_eq!(route(rt.settings())?, "policy");
        assert!(
            rt.publication_mode(
                &p,
                &db.view(&p)?.publisher_state(db.charter(&p)?.current()),
                false
            )
            .is_err()
        );
        sign(true)?;
        assert!(!valid()?);
        assert_eq!(route(rt.settings())?, "grant");
        let mut forged = rt.settings();
        forged.projects.get_mut(&p).unwrap().publication_epoch = Some(db.view(&p)?.epoch);
        assert!(rt.configure(forged).is_err());
        rt.withdraw_publisher(&p)?;
        let fresh = Runtime::new(db.clone(), root.path().into(), None)?;
        assert!(fresh.settings().projects[&p].publication.is_none());
        Ok(())
    }
}
