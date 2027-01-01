//! Match the existing objective or finding commitment locally. Even the
//! selected project is never sent to the relay. No project title, linkage
//! table or raw worker alias is returned to the dashboard.
use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Proposal,
    Delivery,
    Check,
    Review,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub(super) outcome: Id,
    kind: Kind,
    agents: Vec<Id>,
}

impl Entry {
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            valid_hash(&self.outcome)
                && self.agents.len()
                    <= if matches!(self.kind, Kind::Delivery) {
                        16
                    } else {
                        1
                    }
                && self.agents.iter().all(|id| valid_hash(id))
                && self.agents.windows(2).all(|s| s[0] < s[1]),
            INVALID
        );
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Work {
    agents: BTreeSet<Id>,
    proposals: usize,
    deliveries: usize,
    checks: usize,
    reviews: usize,
}

impl Work {
    pub(super) fn observe(&mut self, entry: &Entry) {
        self.agents.extend(entry.agents.iter().cloned());
        match entry.kind {
            Kind::Proposal => self.proposals += 1,
            Kind::Delivery => self.deliveries += 1,
            Kind::Check => self.checks += 1,
            Kind::Review => self.reviews += 1,
        }
    }
    fn combine(&mut self, other: &Self) {
        self.agents.extend(other.agents.iter().cloned());
        self.proposals += other.proposals;
        self.deliveries += other.deliveries;
        self.checks += other.checks;
        self.reviews += other.reviews;
    }
    fn counts(&self) -> Value {
        json!({"agents":self.agents.len(),"proposals":self.proposals,"deliveries":self.deliveries,
            "checks":self.checks,"reviews":self.reviews})
    }
}

fn alias(chain: &[u8; 32], end: u64, outcome: &str) -> Result<Id> {
    let mut h = blake3::Hasher::new_derive_key("kithrail/activity/outcome/v1");
    h.update(chain);
    h.update(&end.to_be_bytes());
    h.update(&hex::decode(outcome)?);
    Ok(h.finalize().to_hex().to_string())
}

fn linked(v: &View, chain: &[u8; 32], end: u64, work: &Map<Work>) -> Result<Work> {
    let scope = v.contribution_scope();
    let objective = |id: &str| digest(&("objective/v1", &scope, id));
    let mut local = Work::default();
    let mut seen = BTreeSet::new();
    let mut include = |id: &str| -> Result<()> {
        let key = alias(chain, end, id)?;
        if let Some(w) = work.get(&key)
            && seen.insert(key)
        {
            local.combine(w);
        }
        Ok(())
    };
    if !work.is_empty() {
        for id in v.objectives.keys() {
            include(&objective(id))?;
        }
        for (id, run) in &v.reproductions {
            if let Some(t) = v.candidates.get(id).and_then(|c| v.tasks.get(&c.task)) {
                let goal = objective(&t.objective);
                for f in &run.findings {
                    include(&digest(&("observed-failure/v1", &goal, &f.failure)))?;
                }
            }
        }
    }
    Ok(local)
}

impl Runtime {
    pub(super) fn project_activity(
        &self,
        head: &Status,
        end: u64,
        totals: &Totals,
    ) -> Result<Value> {
        let chain = hex::decode(head.chain.strip_prefix("0x").context(INVALID)?)?
            .try_into()
            .ok()
            .context(INVALID)?;
        let node = self.db.identity().id();
        let (mut owned, mut contributing) = (Work::default(), Work::default());
        let mut rows = Vec::new();
        let mut syncing = 0usize;
        for project in self.db.projects()? {
            let charter = self.db.charter(&project)?;
            let Ok(grant) = charter.current().grant(&node, kithrail_core::now()) else {
                continue;
            };
            let v = self.access(&project)?;
            if self.db.pending(&project)? > 0 || v.spec.version == 0 {
                syncing += 1;
                continue;
            }
            let work = linked(&v, &chain, end, &totals.work)?;
            if work.proposals + work.deliveries + work.checks + work.reviews == 0 {
                continue;
            }
            let group = if grant.role == Role::Owner {
                &mut owned
            } else {
                &mut contributing
            };
            group.combine(&work);
            rows.push((project, grant.role, charter.head(), work.counts()));
        }
        let mut visible = Vec::new();
        for (project, role, revision, counts) in rows {
            let ch = self.db.charter(&project)?;
            ensure!(
                ch.head() == revision
                    && ch.current().grant(&node, kithrail_core::now()).is_ok()
                    && self.db.pending(&project)? == 0,
                "Project access changed. Refresh the overview."
            );
            visible.push(json!({"project":project,"role":role,"counts":counts}));
        }
        Ok(
            json!({"network":totals.overall.counts(),"owned":owned.counts(),
            "contributing":contributing.counts(),"syncing":syncing,"rows":visible}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Control, RewardRequest, Store};
    use kithrail_core::Grant;
    use kithrail_identity::Identity;
    use std::path::Path;

    fn daemon(root: &Path) -> Result<Arc<Runtime>> {
        std::fs::create_dir_all(root.join("guests"))?;
        Runtime::new(
            Store::open(root.join("db"), Identity::generate())?,
            root.to_owned(),
            None,
        )
    }

    #[tokio::test]
    async fn permission_is_checked_before_contact_and_after_device_session_changes() -> Result<()> {
        let home = tempfile::tempdir()?;
        let rt = daemon(home.path())?;
        for next in [
            None,
            Some(RewardRequest::Disable),
            Some(RewardRequest::Enable),
        ] {
            if let Some(value) = next {
                rt.rewards(value)?;
            }
            assert!(
                rt.network_activity()
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("Pair a wallet")
            );
        }
        crate::rewards::tests::pair_disposable(&rt)?;
        let before = rt.activity_pairing()?;
        rt.rewards(RewardRequest::Revoke)?;
        assert!(rt.activity_pairing().is_err());
        crate::rewards::tests::pair_disposable(&rt)?;
        assert!(before != rt.activity_pairing()?);
        rt.rewards(RewardRequest::Disable)?;
        assert!(rt.activity_pairing().is_err());
        Ok(())
    }

    #[tokio::test]
    async fn local_and_invited_objectives_share_only_aggregate_counts_until_revocation()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let owner = daemon(&root.path().join("owner"))?;
        let peer = daemon(&root.path().join("peer"))?;
        let theirs = owner.control(Control::CreateExample).await?;
        let mine = peer.control(Control::CreateExample).await?;
        let second = peer.control(Control::CreateExample).await?;
        let project = theirs["project"].as_str().unwrap();
        let invitation = owner.db.invite(
            project,
            Grant {
                role: Role::Contributor,
                device: peer.db.identity().device(),
                expires: 0,
                trusted: false,
            },
            600,
        )?;
        peer.db.join(&owner.db.identity().id(), &invitation)?;
        let head = super::super::tests::status();
        let chain: [u8; 32] = hex::decode(&head.chain[2..])?.try_into().unwrap();
        let end = head.end()?;
        let mut totals = Totals::default();
        let agent = "ab".repeat(32);
        for target in [&mine, &second, &theirs] {
            let p = target["project"].as_str().unwrap();
            let key = target["objective"].as_str().unwrap();
            let outcome = digest(&("objective/v1", peer.access(p)?.contribution_scope(), key));
            let tag = alias(&chain, end, &outcome)?;
            assert_ne!(tag, alias(&chain, end + 3600, &outcome)?);
            assert_ne!(tag, alias(&[123; 32], end, &outcome)?);
            let entry = Entry {
                outcome: tag.clone(),
                kind: Kind::Delivery,
                agents: vec![agent.clone()],
            };
            entry.validate()?;
            totals.overall.observe(&entry);
            totals.work.entry(tag).or_default().observe(&entry);
        }
        // A complete first delivery can leave the same zero pending count on
        // both sides of the sync. The desktop needs a separate readiness signal.
        let check_summary = |ready: bool| -> Result<()> {
            let status = peer.dashboard(None)?;
            let joined = status["projects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == project)
                .unwrap();
            assert_eq!(joined["pending"], 0);
            assert_eq!(joined["spec_ready"], ready);
            Ok(())
        };
        check_summary(false)?;
        let before = peer.project_activity(&head, end, &totals)?;
        assert_eq!(before["syncing"], 1);
        assert_eq!(before["contributing"]["deliveries"], 0);
        assert_eq!(before["rows"].as_array().unwrap().len(), 2);
        peer.db.ingest(
            project,
            &owner.db.records(project, &owner.db.record_ids(project)?)?,
        )?;
        check_summary(true)?;
        let local = peer.project_activity(&head, end, &totals)?;
        assert_eq!(local["syncing"], 0);
        assert_eq!(local["owned"], before["owned"]);
        assert_eq!(local["network"], before["network"]);
        assert_eq!(local["network"]["agents"], 1);
        assert_eq!(local["network"]["deliveries"], 3);
        assert_eq!(local["owned"]["agents"], 1);
        assert_eq!(local["owned"]["deliveries"], 2);
        assert_eq!(local["contributing"]["agents"], 1);
        assert_eq!(local["contributing"]["deliveries"], 1);
        assert_eq!(local["rows"].as_array().unwrap().len(), 3);
        let encoded = local.to_string();
        assert!(!encoded.contains(&agent));
        assert!(totals.work.keys().all(|key| !encoded.contains(key)));
        assert!(!encoded.contains(theirs["objective"].as_str().unwrap()));
        owner.db.revoke(project, &peer.db.identity().id())?;
        peer.db.update(project, &owner.db.charter(project)?)?;
        let now = peer.project_activity(&head, end, &totals)?;
        assert_eq!(now["rows"].as_array().unwrap().len(), 2);
        assert_eq!(now["network"], local["network"]);
        assert_eq!(now["owned"], local["owned"]);
        assert_eq!(now["contributing"]["agents"], 0);
        assert!(!now.to_string().contains(project));
        Ok(())
    }
}
