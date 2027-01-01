use super::*;
use kithrail_identity::Identity;

const HOUR: u64 = 3600;
const FIRST: &str = "Reject duplicate entries on the route list";
const FIRST_PROOF: &str =
    "The same platform is returned twice. Add an assertion for consecutive repeated stops.";
const SECOND: &str = "Handle missing train numbers in boarding notices";
const SECOND_PROOF: &str =
    "A missing service number currently produces a blank heading. Check the unnamed service case.";

fn terms(count: u8) -> RenewalTerms {
    RenewalTerms {
        count,
        hours: 8,
        cooldown_hours: 1,
    }
}

fn fixture() -> Result<(tempfile::TempDir, Arc<Runtime>, Id)> {
    let root = tempfile::tempdir()?;
    let store = Store::open(root.path().join("owner"), Identity::generate())?;
    let mut spec = kithrail_project::example()?.0;
    spec.name = "Offline station board".into();
    spec.vision =
        "Keep route lists and notices clear for passengers transferring between trains.".into();
    let project = store.create(spec)?;
    let rt = Runtime::new(store, root.path().into(), None)?;
    Ok((root, rt, project))
}

#[tokio::test]
async fn discovery_status_is_local_bounded_and_compatible_with_older_attempt_markers() -> Result<()>
{
    let (root, rt, p) = fixture()?;
    let v = rt.access(&p)?;
    let basis = v.maintenance_basis(now()).context("no maintenance basis")?;
    let status = || rt.maintenance_status(&v);
    assert_eq!(status()?["attempted"], false);
    rt.db.set_local(&workflow::discovery_key(&p), &basis)?;
    assert_eq!(status()?["attempted"], true);
    assert_eq!(status()?["outcome"], Value::Null);
    let before = rt.db.record_ids(&p)?;
    rt.record_discovery(&p, "different", discovery::Outcome::Malformed)?;
    assert_eq!(status()?["attempted"], false);
    assert_eq!(status()?["outcome"], Value::Null);
    rt.record_discovery(&p, &basis, discovery::Outcome::UnknownReference)?;
    assert_eq!(status()?["attempted"], true);
    assert_eq!(status()?["outcome"]["outcome"], "unknown_reference");
    rt.record_discovery(&p, &basis, discovery::Outcome::Interrupted)?;
    let held = rt.maintenance_status(&v)?;
    assert_eq!(held["attempted"], true);
    assert_eq!(held["alternate"], false);
    assert_eq!(held["outcome"]["outcome"], "interrupted");
    assert_eq!(before, rt.db.record_ids(&p)?);
    rt.record_discovery(&p, &basis, discovery::Outcome::NoGap)?;
    let reloaded = Runtime::new(rt.db.clone(), root.path().into(), None)?;
    let retained = reloaded.maintenance_status(&v)?;
    assert_eq!(retained["outcome"]["outcome"], "no_gap");
    assert_eq!(
        retained["outcome"]["message"],
        discovery::Outcome::NoGap.message()
    );
    assert_eq!(before, rt.db.record_ids(&p)?);
    Ok(())
}

#[tokio::test]
async fn project_owner_inspects_the_exact_terms_and_revocation_survives_restore() -> Result<()> {
    let (root, rt, p) = fixture()?;
    let status = rt
        .control(Control::MaintenanceStatus { project: p.clone() })
        .await?;
    assert_eq!(status["progress"]["phase"], "disabled");
    assert_eq!(status["local_enabled"], false);
    let peer = Store::open(root.path().join("peer"), Identity::generate())?;
    let invite = rt.db.invite(
        &p,
        Grant {
            device: peer.identity().device(),
            role: Role::Maintainer,
            expires: 0,
            trusted: true,
        },
        600,
    )?;
    peer.join(&rt.db.identity().id(), &invite)?;
    let sync = || -> Result<()> {
        peer.ingest(&p, &rt.db.records(&p, &rt.db.record_ids(&p)?)?)?;
        Ok(())
    };
    sync()?;
    assert!(
        peer.append(
            &p,
            Action::MaintenanceWindow {
                scope: peer.view(&p)?.renewal_scope(),
                terms: Some(terms(1))
            }
        )
        .is_err()
    );
    for invalid in [
        terms(0),
        terms(9),
        RenewalTerms {
            hours: 169,
            ..terms(1)
        },
        RenewalTerms {
            hours: 0,
            ..terms(1)
        },
        RenewalTerms {
            hours: 2,
            ..terms(3)
        },
        RenewalTerms {
            cooldown_hours: 0,
            ..terms(1)
        },
        RenewalTerms {
            cooldown_hours: 25,
            ..terms(1)
        },
    ] {
        assert!(rt.configure_renewals(&p, invalid, None).is_err());
    }
    let ask = |approval: Option<Id>| Control::RenewalWindow {
        project: p.clone(),
        terms: terms(2),
        approval,
    };
    let approval = rt.control(ask(None)).await?["approval"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(rt.db.view(&p)?.renewals.is_none());
    assert!(
        rt.configure_renewals(&p, terms(1), Some(&approval))
            .is_err()
    );
    let active = rt.control(ask(Some(approval.clone()))).await?;
    assert_eq!(active["progress"]["phase"], "waiting_for_first");
    assert_eq!(active["progress"]["remaining"], 2);
    assert_eq!(active["local_enabled"], false);
    assert!(rt.control(ask(None)).await.is_err());
    assert!(rt.stop_renewals(&p, &id()).is_err());
    let revision = active["window"]["revision"].as_str().unwrap().to_string();
    sync()?;
    assert_eq!(digest(&peer.view(&p)?), digest(&rt.db.view(&p)?));
    rt.control(Control::StopRenewals {
        project: p.clone(),
        revision: revision.clone(),
    })
    .await?;
    assert!(rt.stop_renewals(&p, &revision).is_err());
    assert!(rt.control(ask(Some(approval))).await.is_err());
    sync()?;
    rt.db.rebuild(&p)?;
    peer.rebuild(&p)?;
    let disabled = peer.view(&p)?;
    assert_eq!(
        disabled.renewal_progress(now()).phase,
        RenewalPhase::Disabled
    );
    assert_eq!(digest(&disabled), digest(&rt.db.view(&p)?));
    assert_eq!(
        disabled.discovery_basis(),
        disabled.maintenance_basis(now())
    );
    Ok(())
}

/// Historical test actions pass through signature verification, the encrypted
/// event log and ordinary replay. Simulated times avoid changing the system
/// clock or weakening the production cooldown.
struct History<'a> {
    store: &'a Store,
    project: &'a str,
    when: u64,
}
impl History<'_> {
    fn view(&self) -> Result<View> {
        self.store.view(self.project)
    }
    fn append(&self, action: Action) -> Result<()> {
        let charter = self.store.charter(self.project)?;
        let current = charter.current();
        let previous = self
            .store
            .records(self.project, &self.store.record_ids(self.project)?)?
            .into_iter()
            .max_by_key(|r| r.value.lamport)
            .unwrap();
        let identity = self.store.identity();
        let event = Event {
            project: self.project.into(),
            epoch: current.epoch,
            policy: charter.head(),
            author: identity.id(),
            seq: previous.value.seq + 1,
            lamport: previous.value.lamport + 1,
            parents: vec![previous.hash()],
            time: self.when,
            action,
        };
        let signed = identity.sign("event", event);
        self.view()?.apply(&signed.hash(), &signed.value, current)?;
        self.store.ingest(self.project, &[signed])?;
        ensure!(
            self.view()?.conflicts.is_empty(),
            "unexpected conflict in fixture"
        );
        Ok(())
    }
    fn agents(&self) -> Result<Vec<Id>> {
        (0..3)
            .map(|n| {
                let agent = Agent {
                    generation: None,
                    node: self.store.identity().id(),
                    provider: "local".into(),
                    model: format!("local-{n}"),
                    family: format!("family-{n}"),
                    context: 8192,
                    weight_license: None,
                    capabilities: ["implement".into(), "review".into(), "discover".into()].into(),
                    profile: Profile {
                        name: "Test Worker".into(),
                        personality: None,
                        presentation: "neutral".into(),
                        avatar: Avatar::default(),
                    },
                };
                let key = agent.id();
                self.append(Action::Profile { agent })?;
                Ok(key)
            })
            .collect()
    }
    fn propose(&self, basis: &str, agent: &str, title: &str, evidence: &str) -> Result<()> {
        self.append(Action::Opportunity {
            basis: basis.into(),
            agent: agent.into(),
            title: title.into(),
            reference: "demo/boarding.py".into(),
            evidence: evidence.into(),
        })
    }
    fn deliver(&self, objective: &str, agents: &[Id], suffix: &str) -> Result<()> {
        let v = self.view()?;
        let document = v.spec.repos.is_empty();
        let work = Work {
            key: "fix".into(),
            title: v.objectives[objective].title.clone(),
            domain: if document { "document" } else { "code" }.into(),
            criteria: vec!["Check the station board against the recorded case".into()],
            needs: Needs::default(),
            risk: Risk::Routine,
            depends: vec![],
        };
        self.append(Action::Plan {
            objective: objective.into(),
            revision: 1,
            tasks: vec![work],
        })?;
        let task = task_id(objective, 1, "fix");
        self.append(Action::Claim {
            agent: agents[0].clone(),
            attempt: suffix.into(),
            score: 10_000,
            until: self.when + 300,
            basis: Some(self.view()?.tasks[&task].basis(&v.spec)),
            task: task.clone(),
        })?;
        self.append(Action::Start {
            attempt: suffix.into(),
        })?;
        let artifact = if document {
            self.store.put(self.project,&serde_json::to_vec(&kithrail_project::ChangeSet{
                version:1,task:task.clone(),spec:digest(&v.spec),bases:v.spec.revisions(),
                summary:"A train with no public service number uses its route name in the notice heading. Retain the scheduled time and destination beside the heading.".into(),
                changes:vec![],
            })?)?
        } else {
            digest(&("artifact", suffix))
        };
        self.append(Action::Submit {
            attempt: suffix.into(),
            artifact: artifact.clone(),
            changes: if document {
                Default::default()
            } else {
                ["demo".into()].into()
            },
            coauthors: Default::default(),
            usage: Usage::default(),
            rebased_from: None,
        })?;
        let candidate = self.view()?.attempts[suffix].result.clone().unwrap();
        let scope = if document {
            Some(self.store.put(self.project,&serde_json::to_vec(&json!({
                "check":"scope","accepted":true,"task":task,"artifact":artifact,"spec":digest(&v.spec)
            }))?)?)
        } else {
            None
        };
        let finding = |n: usize| Finding {
            failure: None,
            check: if document { "scope" } else { "boarding" }.into(),
            passed: true,
            proof: scope
                .clone()
                .unwrap_or_else(|| digest(&("checked", suffix, n))),
        };
        self.append(Action::Validate {
            candidate: candidate.clone(),
            checks: vec![finding(0)],
        })?;
        for (n, reviewer) in agents.iter().enumerate().skip(1) {
            self.append(Action::Review {
                candidate: candidate.clone(),
                reviewer: reviewer.clone(),
                approve: true,
                blocking: false,
                suggestion: None,
                evidence:
                    "I reproduced the reported condition and validated the corrected display."
                        .into(),
                reruns: if document { vec![] } else { vec![finding(n)] },
            })?;
        }
        assert!(
            self.view()?.maintenance_basis(self.when + HOUR).is_none(),
            "votes alone cannot authorize another objective"
        );
        if document {
            return self.append(Action::Accept {
                candidate,
                receipts: vec![],
            });
        }
        self.append(Action::Adopt {
            candidate,
            commits: vec![ExternalCommit {
                repo: "demo".into(),
                base: v.spec.repos[0].revision.clone(),
                commit: suffix.repeat(40),
                tree: "e".repeat(40),
            }],
        })?;
        Ok(())
    }
}

pub(crate) fn seed_idle_grant(store: &Store, p: &str) -> Result<Id> {
    let h = History {
        store,
        project: p,
        when: now() - 2 * HOUR,
    };
    let agents = h.agents()?;
    h.append(Action::MaintenanceWindow {
        scope: h.view()?.renewal_scope(),
        terms: Some(terms(1)),
    })?;
    let basis = h.view()?.discovery_basis().unwrap();
    h.append(Action::Opportunity {
        basis: basis.clone(),
        agent: agents[0].clone(),
        title: SECOND.into(),
        reference: h
            .view()?
            .spec
            .vision
            .lines()
            .next()
            .context("first source")?
            .into(),
        evidence: SECOND_PROOF.into(),
    })?;
    h.deliver(&basis, &agents, "first")?;
    assert_eq!(h.view()?.renewal_progress(now()).phase, RenewalPhase::Ready);
    Ok(basis)
}

#[test]
fn accepted_document_earns_one_chance_and_a_new_direction_ends_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path().join("db"), Identity::generate())?;
    let p = db.create(crate::tests::project())?;
    let original = seed_idle_grant(&db, &p)?;
    let initial = db.view(&p)?;
    assert_eq!(initial.renewal_progress(now()).predecessor, Some(original));
    let offer = initial.maintenance_basis(now()).unwrap();
    db.append(
        &p,
        Action::Objective {
            id: "human".into(),
            title: "Inspect ticket machines before the morning arrivals".into(),
            priority: Priority::Directed,
            revision: 1,
        },
    )?;
    let changed = db.view(&p)?;
    assert_eq!(changed.renewal_progress(now()).phase, RenewalPhase::Changed);
    assert_ne!(changed.maintenance_basis(now()), Some(offer));
    Ok(())
}

#[test]
fn two_adoptions_replay_once_and_no_idle_loop_escapes_the_cap() -> Result<()> {
    let (_root, rt, p) = fixture()?;
    let started = now() - 4 * HOUR;
    let mut h = History {
        store: &rt.db,
        project: &p,
        when: started,
    };
    let agents = h.agents()?;
    h.append(Action::MaintenanceWindow {
        scope: h.view()?.renewal_scope(),
        terms: Some(terms(1)),
    })?;
    let first = h.view()?.discovery_basis().unwrap();
    h.propose(&first, &agents[0], FIRST, FIRST_PROOF)?;
    h.deliver(&first, &agents, "a")?;
    let delivered = h.view()?;
    assert_eq!(
        delivered.renewal_progress(started + HOUR - 1).phase,
        RenewalPhase::CoolingDown
    );
    assert!(delivered.maintenance_basis(started + HOUR - 1).is_none());
    let due = started + HOUR;
    let second = delivered.maintenance_basis(due).unwrap();
    assert_ne!(first, second);
    assert!(delivered.discovery_basis().is_none());
    assert!(eligible(&delivered, &second, &Payment::Free));
    let capped = Payment::HardCap {
        account: "offline".into(),
        non_reloading: true,
        ceiling_micros: 1,
        calls_per_statement: 1,
        expires: now() + 120,
    };
    assert!(!eligible(&delivered, &second, &capped));
    let included = |overages_disabled| Payment::Included {
        account: "offline".into(),
        overages_disabled,
        expires: now() + 120,
    };
    assert!(eligible(&delivered, &second, &included(true)));
    assert!(!eligible(&delivered, &second, &included(false)));
    assert!(
        h.propose(&second, &agents[0], SECOND, SECOND_PROOF)
            .is_err(),
        "early proposal passed"
    );
    let mut paused = delivered.clone();
    paused.paused = true;
    assert!(paused.maintenance_basis(due).is_none());
    let mut changed = delivered.clone();
    changed.epoch += 1;
    assert_eq!(changed.renewal_progress(due).phase, RenewalPhase::Changed);
    assert!(changed.maintenance_basis(due).is_none());
    let mut revised = delivered.clone();
    revised.spec.vision = "Use shorter station notices in the next edition.".into();
    assert_eq!(revised.renewal_progress(due).phase, RenewalPhase::Changed);
    assert_ne!(revised.maintenance_basis(due).as_ref(), Some(&second));
    let mut reopened = delivered.clone();
    reopened.candidates.values_mut().next().unwrap().reopened = true;
    assert!(reopened.maintenance_basis(due).is_none());
    assert_eq!(
        delivered.renewal_progress(started + 8 * HOUR).phase,
        RenewalPhase::Expired
    );
    assert!(delivered.maintenance_basis(started + 8 * HOUR).is_none());
    h.when = due;
    assert!(h.propose(&second, &agents[0], FIRST, SECOND_PROOF).is_err());
    assert!(
        h.propose(&second, &agents[0], SECOND, &FIRST_PROOF.to_uppercase())
            .is_err()
    );
    h.propose(&second, &agents[0], SECOND, SECOND_PROOF)?;
    assert!(
        h.propose(&second, &agents[1], SECOND, SECOND_PROOF)
            .is_err()
    );
    h.deliver(&second, &agents, "b")?;
    rt.db.rebuild(&p)?;
    let end = h.view()?;
    assert_eq!(end.maintenance.len(), 2);
    let source = &end.maintenance[&second];
    assert!(end.knowledge[&source.note].links.contains(&first));
    assert!(
        end.knowledge[&source.note]
            .links
            .contains(&source.renewal.as_ref().unwrap().grant)
    );
    assert_eq!(
        end.maintenance[&second]
            .renewal
            .as_ref()
            .unwrap()
            .predecessor,
        first
    );
    assert_eq!(end.renewal_progress(now()).phase, RenewalPhase::Exhausted);
    assert!(end.maintenance_basis(now()).is_none());
    let preview = rt.configure_renewals(&p, terms(1), None)?;
    let approved = rt.configure_renewals(&p, terms(1), preview["approval"].as_str())?;
    assert_eq!(approved["progress"]["predecessor"], second);
    let proposed = h.view()?.maintenance_basis(now()).unwrap();
    rt.stop_renewals(&p, approved["window"]["revision"].as_str().unwrap())?;
    assert!(h.view()?.maintenance_basis(now()).is_none());
    assert!(
        h.propose(
            &proposed,
            &agents[0],
            "Handle luggage on the final service",
            "Boarding after midnight requires another check against the morning timetable."
        )
        .is_err()
    );
    Ok(())
}
