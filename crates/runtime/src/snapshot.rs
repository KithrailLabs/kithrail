//! Inspect the precise, pinned share locally. The preview is disposable and
//! sends nothing to peers. Rebuild the inputs on confirmation and reject a
//! different tree or policy, including a change during archive creation.
use super::*;
use kithrail_project::Tree;

const PAGE: usize = 64;
const MIB: u64 = 1024 * 1024;

struct Inputs {
    tree: Tree,
    policy: Id,
    id: Id,
    token: CancellationToken,
    recipients: Vec<Value>,
    epoch: u64,
}

impl Runtime {
    async fn share_inputs(&self, project: &str, expected: Option<&str>) -> Result<Inputs> {
        let token = self.state.lock().configuration.child_token();
        let view = self.access(project)?;
        let ch = self.db.charter(project)?;
        let p = ch.current();
        let node = self.db.identity().id();
        ensure!(
            (p.publisher == node || p.owner == node) && p.epoch == view.epoch,
            "snapshot requires an owner or publisher with the current policy"
        );
        let at = now();
        ensure!(
            p.grants.values().all(|g| g.active(at)),
            "wait for the owner to rotate expired access before sharing"
        );
        ensure!(
            !self.assigned(&view)?.replicated_input && !view.spec.repos.is_empty(),
            "select approved local inputs to share"
        );
        // Inventory is metadata only. Large projects still need the preview
        // even if the selected files exceed this device's artifact limit.
        let limit = 1 << 40;
        let tree = tokio::select! {
            _=token.cancelled()=>bail!("local settings changed during snapshot inspection"),
            outcome=tokio::time::timeout(Duration::from_secs(60),self.input_tree(&view,limit))=>
                outcome.context("snapshot inspection timed out")??,
        };
        let policy = ch.head();
        let id = digest(&("share/1", project, &policy, tree.fingerprint()));
        ensure!(
            !token.is_cancelled()
                && expected.is_none_or(|v| v == id)
                && self.db.charter(project)?.head() == policy
                && self.access(project)?.spec == tree.spec,
            "files or project access changed. Inspect the snapshot again"
        );
        let recipients = p
            .grants
            .iter()
            .filter(|(who, _)| **who != node)
            .map(|(device, g)| json!({"device":device, "role":g.role, "expires":g.expires}))
            .collect();
        Ok(Inputs {
            tree,
            policy,
            id,
            token,
            recipients,
            epoch: p.epoch,
        })
    }

    pub(crate) async fn preview_share(
        &self,
        project: &str,
        expected: Option<&str>,
        query: &str,
        offset: usize,
    ) -> Result<Value> {
        ensure!(query.len() <= 1024, "enter a shorter path");
        let inputs = self.share_inputs(project, expected).await?;
        let tree = &inputs.tree;
        let needle = query.trim().to_lowercase();
        let mut counts: Map<(usize, u64)> = Map::new();
        let mut files = Vec::new();
        let mut matches = 0;
        for (path, file) in &tree.files {
            let count = counts.entry(file.repo.clone()).or_default();
            count.0 += 1;
            count.1 += file.size;
            if !needle.is_empty() && !path.to_lowercase().contains(&needle) {
                continue;
            }
            if matches >= offset && files.len() < PAGE {
                files.push(json!({"path":path, "size":file.size, "executable":file.executable}));
            }
            matches += 1;
        }
        ensure!(offset == 0 || offset < matches, "page outside the snapshot");
        let repositories = tree
            .spec
            .repos
            .iter()
            .map(|r| {
                let (count, bytes) = counts.get(&r.name).copied().unwrap_or_default();
                json!({"name":r.name,"revision":r.revision,"files":count,"bytes":bytes})
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "id":inputs.id,"epoch":inputs.epoch,"recipients":inputs.recipients,
            "repositories":repositories,"spec":digest(&tree.spec),"total":tree.files.len(),
            "cache_limit":u64::from(self.settings().max_cache_mib)*MIB,
            "cache_remaining":self.db.cache_remaining()?,
            "bytes":tree.total,"files":files,"matches":matches,"offset":offset,"page_size":PAGE
        }))
    }

    pub async fn share(&self, project: &str, expected: Option<&str>) -> Result<Snapshot> {
        let cancel = self.state.lock().configuration.child_token();
        let progress = self.start_install(project, 0, &cancel)?;
        progress.snapshot(0, 0);
        let inputs = tokio::select! {
            biased;
            _=self.stop.cancelled()=>bail!("node stopping"),
            _=cancel.cancelled()=>bail!("snapshot cancelled"),
            result=self.share_inputs(project,expected)=>result?,
        };
        let limits = self.settings().limits();
        let total = inputs.tree.total;
        ensure!(
            total <= u64::from(limits.max_cache_mib) * MIB,
            "the selection exceeds the snapshot cache limit. Narrow the project inputs"
        );
        let mut stage = self.db.stage_snapshot(project, &inputs.policy)?;
        let mut received = 0u64;
        let mut add = |data: &[u8]| -> Result<Id> {
            ensure!(
                !cancel.is_cancelled() && !self.stop.is_cancelled(),
                "snapshot cancelled"
            );
            // Keep the device's free-space floor during the encrypted write,
            // WAL checkpoint and possible interruption cleanup.
            let buffer = 3 * ((data.len() as u64 + 48).div_ceil(MIB) + 1);
            ensure!(
                kithrail_isolation::free_mib(&self.home)?
                    >= u64::from(limits.guest.min_free_mib) + buffer,
                "insufficient disk space to create the encrypted snapshot"
            );
            stage.put(data)
        };
        progress.snapshot(0, total);
        let archive = tokio::select! {
            biased;
            _=self.stop.cancelled()=>bail!("node stopping"),
            _=cancel.cancelled()=>bail!("snapshot cancelled"),
            result=inputs.tree.archive(|data|{
                let id=add(data)?;
                received+=data.len() as u64;
                progress.snapshot(received,total);
                Ok(id)
            })=>result?,
        };
        progress.finalizing();
        let snapshot = Snapshot {
            spec: archive.spec.clone(),
            manifest: add(&serde_json::to_vec(&archive)?)?,
            chunks: archive.chunks(),
            bytes: inputs.tree.total,
        };
        {
            let _settings = self.state.lock();
            ensure!(
                !inputs.token.is_cancelled() && !cancel.is_cancelled() && !self.stop.is_cancelled(),
                "snapshot cancelled or local settings changed"
            );
            stage.commit(snapshot.clone())?;
        }
        self.bump(project);
        Ok(snapshot)
    }
}
