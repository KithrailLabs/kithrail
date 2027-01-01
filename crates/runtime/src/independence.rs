//! Owner-attested control groups. No financial input is accepted. The
//! technical result remains subject to the ordinary independent checks.
use super::*;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewGroups {
    Ordinary,
    Independent {
        groups: Vec<Vec<Id>>,
        exclude: Vec<Id>,
    },
}
impl ReviewGroups {
    fn resolve(self, policy: &Policy) -> Result<Option<ReviewRoster>> {
        let Self::Independent { groups, exclude } = self else {
            return Ok(None);
        };
        ensure!(
            !groups.is_empty() && groups.len() <= policy.grants.len(),
            "supply one group per known operator"
        );
        let mut operators = Map::new();
        for mut members in groups {
            ensure!(
                !members.is_empty() && members.len() <= policy.grants.len(),
                "empty or oversized operator group"
            );
            members.sort();
            let group = digest(&("kithrail/operator/v1", &policy.project, &members));
            for id in members {
                policy.grant(&id, now())?;
                ensure!(
                    operators.insert(id, group.clone()).is_none(),
                    "a device may appear in only one group"
                );
            }
        }
        let mut excluded = BTreeSet::new();
        for id in exclude {
            excluded.insert(
                operators
                    .get(&id)
                    .context("excluded member is outside the roster")?
                    .clone(),
            );
        }
        let roster = ReviewRoster {
            operators,
            excluded,
        };
        roster.check(&policy.grants)?;
        Ok(Some(roster))
    }
}

impl Runtime {
    pub(super) fn review_groups(
        &self,
        project: &str,
        proposal: Option<ReviewGroups>,
        confirm: Option<Id>,
    ) -> Result<Value> {
        let v = self.access(project)?;
        let ch = self.db.charter(project)?;
        let policy = ch.current();
        ensure!(v.epoch == policy.epoch, "policy changed, refresh first");
        let members = policy
            .grants
            .iter()
            .filter(|(_, g)| g.active(now()))
            .map(|(k, g)| json!({"device":k,"trusted_execution":g.trusted && g.can_execute()}))
            .collect::<Vec<_>>();
        let Some(input) = proposal else {
            ensure!(
                confirm.is_none(),
                "preview the complete proposal before confirming"
            );
            return Ok(json!({"epoch":v.epoch,"current":policy.public_reviews,"members":members}));
        };
        ensure!(
            policy.owner == self.db.identity().id(),
            "only the project owner can attest operator groups"
        );
        let updated = input.resolve(policy)?;
        ensure!(
            updated != policy.public_reviews,
            "operator policy is unchanged"
        );
        let state = v.publisher_state(policy);
        let approval = digest(&("kithrail/operator-policy/v1", project, &state, &updated));
        let eligible = updated.as_ref().map(|r| {
            r.operators
                .iter()
                .filter_map(|(node, group)| {
                    policy
                        .execution_grant(node, now())
                        .is_ok_and(|g| g.trusted && !r.excluded.contains(group))
                        .then_some(group)
                })
                .collect::<BTreeSet<_>>()
                .len()
        });
        if let Some(key) = confirm {
            ensure!(
                key == approval,
                "policy preview changed, inspect the proposed groups again"
            );
            let signed = self.db.set_review_roster(project, &state, updated)?;
            self.interrupt_obsolete(project);
            self.bump(project);
            return Ok(
                json!({"epoch":signed.current().epoch,"current":signed.current().public_reviews,"policy":signed.head()}),
            );
        }
        Ok(
            json!({"epoch":v.epoch,"proposed":updated,"eligible_operators":eligible,
            "ready":v.paused && !policy.allow_publish && v.publishing().is_none() && self.db.pending(project)?==0,
            "effect":"Rotate project keys and invalidate outstanding candidate approvals. Resume work and enroll any publisher separately.",
            "approval":approval}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    fn publish(db: &Store, host: &Store, p: &str, action: Action) -> Result<()> {
        db.update(p, &host.charter(p)?)?;
        db.ingest(p, &host.records(p, &host.record_ids(p)?)?)?;
        db.append(p, action)?;
        host.ingest(p, &db.records(p, &db.record_ids(p)?)?)?;
        Ok(())
    }

    #[test]
    fn same_operator_and_unassigned_devices_cannot_approve_or_validate() -> Result<()> {
        let root = tempfile::tempdir()?;
        let new = |name: &str| Store::open(root.path().join(name), Identity::generate());
        let owner = new("author")?;
        let p = owner.create(ProjectSpec::observe("Search", "Keep a stable order"))?;
        let rt = Runtime::new(owner.clone(), root.path().into(), None)?;
        let peers = (0..8)
            .map(|i| new(&i.to_string()))
            .collect::<Result<Vec<_>>>()?;
        for db in &peers {
            let invitation = owner.invite(
                &p,
                Grant {
                    device: db.identity().device(),
                    role: Role::Executor,
                    trusted: true,
                    expires: 0,
                },
                600,
            )?;
            db.join(&owner.identity().id(), &invitation)?;
        }
        let device = |i: usize| peers[i].identity().id();
        let request = || ReviewGroups::Independent {
            groups: vec![
                vec![owner.identity().id(), device(0)],
                vec![device(1)],
                vec![device(2), device(3), device(4)],
                vec![device(5)],
                vec![device(6)],
            ],
            exclude: vec![device(5)],
        };
        let preview = rt.review_groups(&p, Some(request()), None)?;
        assert_eq!(preview["ready"], false);
        let stale = preview["approval"].as_str().unwrap().to_string();
        assert!(
            rt.review_groups(&p, Some(request()), Some(stale.clone()))
                .is_err()
        );
        owner.append(&p, Action::Pause { paused: true })?;
        assert!(rt.review_groups(&p, Some(request()), Some(stale)).is_err());
        assert!(
            rt.review_groups(
                &p,
                Some(ReviewGroups::Independent {
                    groups: vec![vec![device(1)], vec![device(1)]],
                    exclude: vec![]
                }),
                None
            )
            .is_err()
        );
        let preview = rt.review_groups(&p, Some(request()), None)?;
        assert_eq!(preview["eligible_operators"], 4);
        let confirm = preview["approval"].as_str().map(str::to_owned);
        rt.review_groups(&p, Some(request()), confirm.clone())?;
        assert!(rt.review_groups(&p, Some(request()), confirm).is_err());
        owner.append(&p, Action::Pause { paused: false })?;
        let profile = |node: Id, i: usize| Agent {
            generation: None,
            node,
            provider: "local".into(),
            model: format!("test-{i}"),
            family: "test".into(),
            capabilities: ["implement".to_owned(), "review".to_owned()].into(),
            profile: Profile {
                personality: None,
                name: "Fixture Worker".into(),
                presentation: "neutral".into(),
                avatar: Default::default(),
            },
            weight_license: None,
            context: 8192,
        };
        let author = profile(owner.identity().id(), 8);
        owner.append(
            &p,
            Action::Profile {
                agent: author.clone(),
            },
        )?;
        for (i, db) in peers.iter().enumerate() {
            publish(
                db,
                &owner,
                &p,
                Action::Profile {
                    agent: profile(device(i), i),
                },
            )?;
        }
        owner.append(
            &p,
            Action::Objective {
                id: "goal".into(),
                title: "Describe stable sorting".into(),
                priority: Priority::Directed,
                revision: 1,
            },
        )?;
        owner.append(
            &p,
            Action::Plan {
                objective: "goal".into(),
                revision: 1,
                tasks: vec![Work {
                    key: "task".into(),
                    title: "Document tied results".into(),
                    criteria: vec!["Keep query order".into()],
                    domain: "search".into(),
                    risk: Risk::Routine,
                    depends: vec![],
                    needs: Default::default(),
                }],
            },
        )?;
        let task = task_id("goal", 1, "task");
        owner.append(
            &p,
            Action::Claim {
                task,
                agent: author.id(),
                attempt: "first".into(),
                until: now() + 120,
                score: 80,
                basis: None,
            },
        )?;
        owner.append(
            &p,
            Action::Start {
                attempt: "first".into(),
            },
        )?;
        owner.append(
            &p,
            Action::Submit {
                attempt: "first".into(),
                changes: Default::default(),
                artifact: digest("draft"),
                usage: Default::default(),
                coauthors: Default::default(),
                rebased_from: None,
            },
        )?;
        let candidate = owner.view(&p)?.attempts["first"].result.clone().unwrap();
        let validation = || Action::Validate {
            candidate: candidate.clone(),
            checks: vec![Finding {
                failure: None,
                check: "scope".into(),
                passed: true,
                proof: digest("test"),
            }],
        };
        for i in [0, 5, 7] {
            assert!(publish(&peers[i], &owner, &p, validation()).is_err());
        }
        publish(&peers[1], &owner, &p, validation())?;
        let vote = |i| Action::Review {
            candidate: candidate.clone(),
            reviewer: profile(device(i), i).id(),
            approve: true,
            blocking: false,
            evidence: "Checked input ordering on three tied results.".into(),
            suggestion: None,
            reruns: vec![],
        };
        publish(&peers[2], &owner, &p, vote(2))?;
        for i in [0, 1, 3, 4, 5, 7] {
            assert!(
                publish(&peers[i], &owner, &p, vote(i)).is_err(),
                "operator {i} should not count"
            );
        }
        publish(&peers[6], &owner, &p, vote(6))?;
        owner.rebuild(&p)?;
        let v = owner.view(&p)?;
        assert_eq!(v.candidates[&candidate].reviews.len(), 2);
        assert_eq!(
            v.candidates[&candidate].gate(v.epoch, &v.spec),
            Gate::Approved
        );
        owner.revoke(&p, &device(4))?;
        assert!(
            !owner
                .charter(&p)?
                .current()
                .public_reviews
                .as_ref()
                .unwrap()
                .operators
                .contains_key(&device(4))
        );
        Ok(())
    }
}
