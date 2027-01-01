//! Explicit opt-in to a device-local Cargo registry. Only committed crates.io
//! checksums are eligible. The host never opens the archive or runs Cargo.
//! All project and package code executes inside the existing private guest.
use super::*;
use crate::workflow::setup::Hold;
use kithrail_isolation::Session;
use kithrail_project::{CargoPlan, Package, Tree};
use std::collections::BTreeSet;
const MIB: u64 = 1048576;

#[derive(Serialize, Deserialize)]
struct Layer {
    id: Id,
    plan: CargoPlan,
    bytes: u64,
    created: u64,
}

const CONFIG: &[u8] = br#"[source.crates-io]
replace-with = "kithrail-local"

[source.kithrail-local]
local-registry = "/work/.kithrail-registry"

[net]
offline = true
"#;

struct CacheGuard<'a>(&'a Store);
impl Drop for CacheGuard<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.0.clear_unreferenced_packages() {
            tracing::warn!(error=%e,"package cleanup will retry at startup");
        }
    }
}

struct Transfer {
    client: reqwest::Client,
    quota: u64,
    used: u64,
}
impl Transfer {
    async fn download(&mut self, url: String, limit: u64) -> Result<Vec<u8>> {
        let limit = limit.min(self.quota.saturating_sub(self.used));
        ensure!(limit > 0, "dependency transfer allowance exhausted");
        let mut response = self
            .client
            .get(url)
            .send()
            .await
            .map_err(reqwest::Error::without_url)?;
        ensure!(
            response.status() == reqwest::StatusCode::OK,
            "registry returned {}",
            response.status()
        );
        ensure!(
            response.content_length().is_none_or(|n| n <= limit),
            "dependency exceeds the remaining allowance or per-file limit"
        );
        let mut result = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)?
        {
            ensure!(
                chunk.len() as u64 + result.len() as u64 <= limit,
                "dependency transfer limit reached"
            );
            self.used += chunk.len() as u64;
            result.extend_from_slice(&chunk);
        }
        Ok(result)
    }

    async fn package(
        &mut self,
        db: &Store,
        p: &Package,
        index: &mut (String, Vec<u8>),
    ) -> Result<()> {
        if db.package_size(&p.checksum)?.is_some() {
            let (meta, _) = db.package(&p.checksum)?;
            return p.verify_metadata(&meta);
        }
        let path = p.index_path()?;
        if index.0 != path {
            let body = self
                .download(format!("https://index.crates.io/{path}"), 16 * MIB)
                .await?;
            *index = (path, body);
        }
        let row = index
            .1
            .split(|b| *b == b'\n')
            .find(|s| p.verify_metadata(s).is_ok())
            .context("the locked version and checksum are missing or withdrawn from crates.io")?;
        let file = p.filename()?;
        let archive = self
            .download(
                format!("https://static.crates.io/crates/{}/{file}", p.name),
                db.cache_remaining()?.min(64 * MIB),
            )
            .await?;
        db.cache_package(&p.checksum, row, &archive)
    }
}

impl Runtime {
    // Dispatch is synchronous. Remember only a proven mismatch, not every
    // change of revision. An unrelated publication can reuse the same locks.
    pub(crate) fn cargo_problem(&self, v: &View) -> Result<Option<&'static str>> {
        let Some(layer) = self.db.cargo_layer::<Layer>(&v.project)? else {
            return Ok((!v.spec.cargo_roots.is_empty()).then_some(Hold::CargoRequired.message()));
        };
        let stale = layer.plan.locks.is_empty()
            || layer.plan.roots != v.spec.cargo_roots
            || layer
                .plan
                .roots
                .keys()
                .any(|p| !layer.plan.locks.contains_key(p))
            || self
                .stale_cargo
                .lock()
                .get(&v.project)
                .is_some_and(|(spec, id)| id == &layer.id && *spec == digest(&v.spec));
        Ok(stale.then_some(Hold::CargoStale.message()))
    }

    // Use the exact authorized tree, including replicated inputs and signed
    // integrations. Never use the working copy or the checkout's current HEAD.
    fn checked_layer(&self, v: &View, tree: &Tree) -> Result<Option<Layer>> {
        ensure!(tree.spec == v.spec, "pinned workspace changed");
        let layer = self.db.cargo_layer::<Layer>(&v.project)?;
        if let Some(layer) = &layer {
            if !layer.plan.applicable(tree) {
                self.stale_cargo
                    .lock()
                    .insert(v.project.clone(), (digest(&v.spec), layer.id.clone()));
                bail!(Hold::CargoStale);
            }
        } else if !tree.spec.cargo_roots.is_empty() {
            bail!(Hold::CargoRequired);
        }
        Ok(layer)
    }

    pub(super) fn preflight_cargo(&self, v: &View, tree: &Tree) -> Result<()> {
        self.checked_layer(v, tree).map(drop)
    }
    /// There is deliberately no network path in materialization. A model or
    /// project edit to a lockfile can never trigger automatic downloads.
    pub(crate) async fn materialize(
        &self,
        session: &mut Session,
        v: &View,
        tree: &Tree,
    ) -> Result<()> {
        if let Some(layer) = self.checked_layer(v, tree)? {
            let mut groups = Map::<Vec<u8>>::new();
            for p in &layer.plan.packages {
                let (line, archive) = self
                    .db
                    .package(&p.checksum)
                    .context("missing or damaged cached archive")?;
                p.verify_metadata(&line)?;
                let part = groups.entry(p.index_path()?).or_default();
                part.extend_from_slice(&line);
                part.push(b'\n');
                session
                    .seed(
                        &format!(".kithrail-registry/{}", p.filename()?),
                        &archive,
                        false,
                    )
                    .await?;
            }
            for (path, data) in groups {
                session
                    .seed(&format!(".kithrail-registry/index/{path}"), &data, false)
                    .await?;
            }
            session.seed(".cargo/config.toml", CONFIG, false).await?;
        }
        session.materialize(tree).await
    }
    pub(crate) fn cargo_status(&self, p: &str) -> Result<Option<Value>> {
        Ok(self.db.cargo_layer::<Layer>(p)?.map(|layer| {
            json!({"id":layer.id,"locks":layer.plan.locks.keys().collect::<Vec<_>>(),
            "count":layer.plan.packages.len(),"bytes":layer.bytes,"created":layer.created})
        }))
    }
    pub(crate) async fn inspect_cargo(&self, v: &View, locks: &[Id]) -> Result<Value> {
        let tree = self.context_tree(v).await?;
        let choices = tree.cargo_locks();
        ensure!(
            choices.len() <= 4096,
            "narrow the repository selection before inspecting dependencies"
        );
        if locks.is_empty() {
            return Ok(json!({"choices":choices,"installed":self.cargo_status(&v.project)?}));
        }
        let plan = tree.cargo_plan(locks).await?;
        let mut cached = 0;
        for p in &plan.packages {
            if self.db.package_size(&p.checksum)?.is_some() {
                cached += 1;
            }
        }
        let id = digest(&(&v.project, digest(&v.spec), &plan));
        Ok(
            json!({"choices":choices,"installed":self.cargo_status(&v.project)?,"plan":plan,"id":id,"cached":cached}),
        )
    }
    pub(crate) async fn prepare_cargo(
        &self,
        v: &View,
        locks: &[Id],
        id: &str,
        quota_mib: u32,
    ) -> Result<Value> {
        self.db
            .charter(&v.project)?
            .current()
            .execution_grant(&self.db.identity().id(), now())?;
        ensure!(
            quota_mib <= 4096,
            "use a download allowance from 0 to 4,096 MiB"
        );
        let config = self.state.lock().configuration.child_token();
        let tree = self.context_tree(v).await?;
        let plan = tree.cargo_plan(locks).await?;
        ensure!(
            !plan.packages.is_empty() && id == digest(&(&v.project, digest(&v.spec), &plan)),
            "dependency plan changed or is empty"
        );
        let p = &v.project;
        let guard = self.start_install(p, plan.packages.len(), &config)?;
        let mut transfer = Transfer {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("Kithrail/", env!("CARGO_PKG_VERSION")))
                .timeout(Duration::from_secs(120))
                .connect_timeout(Duration::from_secs(15))
                .https_only(true)
                .build()?,
            quota: u64::from(quota_mib) * MIB,
            used: 0,
        };
        guard.package(0, "Cargo registry", 0, transfer.quota);
        let floor = {
            let state = self.state.lock();
            ensure!(
                state.jobs.values().all(|j| &j.project != p),
                "finish or stop the project's work before changing dependencies"
            );
            u64::from(state.settings.limits().guest.min_free_mib)
        };
        let _cleanup = CacheGuard(&self.db);
        let mut index = (String::new(), Vec::new());
        let mut bytes = 0;
        let mut hashes = BTreeSet::new();
        for (i, package) in plan.packages.iter().enumerate() {
            ensure!(
                !config.is_cancelled() && !self.stop.is_cancelled(),
                "setup cancelled"
            );
            let current = self.db.charter(p)?;
            current
                .current()
                .execution_grant(&self.db.identity().id(), now())?;
            ensure!(
                current.current().epoch == v.epoch,
                "project permissions changed. Inspect dependencies again"
            );
            let alias = format!("{} {}", package.name, package.version);
            guard.package(i + 1, &alias, transfer.used, transfer.quota);
            if self.db.package_size(&package.checksum)?.is_none() {
                let required = transfer.quota.saturating_sub(transfer.used).min(64 * MIB);
                ensure!(
                    kithrail_isolation::free_mib(&self.home)? >= floor + 3 * required.div_ceil(MIB),
                    "insufficient storage for the encrypted dependency cache"
                );
            }
            tokio::select! {
                _=config.cancelled()=>bail!("setup cancelled"),
                _=self.stop.cancelled()=>bail!("node stopping"),
                result=transfer.package(&self.db,package,&mut index)=>result.map_err(|e|anyhow::anyhow!("{alias} · {e}"))?,
            }
            bytes += self
                .db
                .package_size(&package.checksum)?
                .context("missing verified crate")?
                + 1;
            hashes.insert(package.checksum.clone());
        }
        guard.finalizing();
        let layer = Layer {
            id: id.into(),
            plan,
            bytes,
            created: now(),
        };
        let state = self.state.lock();
        ensure!(
            !config.is_cancelled() && !self.stop.is_cancelled(),
            "setup cancelled"
        );
        let latest = self.db.view(p)?;
        ensure!(
            digest(&latest.spec) == digest(&v.spec)
                && latest.epoch == v.epoch
                && state.settings.projects.get(p).is_some_and(|a| a.covers(v)),
            "project changed during preparation"
        );
        self.db.install_layer(p, Some(&layer), &hashes)?;
        self.stale_cargo.lock().remove(p);
        self.db.remove_local(&format!("baseline/{p}"))?;
        drop(state);
        self.bump("");
        Ok(json!({"installed":self.cargo_status(p)?,"downloaded":transfer.used}))
    }
    pub(crate) fn remove_cargo(&self, project: &str, id: &str) -> Result<()> {
        let state = self.state.lock();
        ensure!(
            state.installation.is_none() && state.jobs.values().all(|j| j.project != project),
            "finish setup and local project jobs first"
        );
        ensure!(
            self.cargo_status(project)?.is_some_and(|v| v["id"] == id),
            "the installed registry has changed"
        );
        self.db
            .install_layer::<Layer>(project, None, &BTreeSet::new())?;
        self.stale_cargo.lock().remove(project);
        self.db.remove_local(&format!("baseline/{project}"))?;
        drop(state);
        self.bump("");
        Ok(())
    }
}
