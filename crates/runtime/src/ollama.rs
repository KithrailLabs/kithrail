//! Node-local model authority. Tags, manifests, file locations and license
//! receipts stay in this node's encrypted local table, outside project events.
use super::*;
use kithrail_identity::Signed;
#[cfg(unix)]
use kithrail_inference::ollama::{Candidate, Library};
use kithrail_inference::{
    Model, Worker, WorkerConfig, catalog,
    ollama::{Authorized, Receipt},
};
use std::path::Path;

pub(super) const RECEIPTS: &str = "ollama/imports/v1";
pub(super) const MAX_IMPORTS: usize = 128;
const MIB: u64 = 1 << 20;
pub(super) type Receipts = Map<Signed<Receipt>>;

pub(super) struct LocalModels {
    pub models: Vec<Model>,
    pub imports: Map<Authorized>,
}

impl LocalModels {
    pub fn read(db: &Store) -> Result<Self> {
        let mut models = catalog()?;
        let mut imports = Map::new();
        let records: Receipts = db.local(RECEIPTS)?.unwrap_or_default();
        ensure!(
            records.len() <= MAX_IMPORTS,
            "Too many signed local model receipts"
        );
        for (key, signed) in records {
            let auth = Authorized::verify(&signed, &db.identity().id())?;
            let stored = &auth.candidate().model;
            ensure!(
                key == stored.name
                    && !auth.candidate().built_in
                    && !models.iter().any(|m| m.name == key),
                "Duplicate or invalid local model authorization"
            );
            models.push(stored.clone());
            imports.insert(key, auth);
        }
        Ok(Self { models, imports })
    }

    pub fn labels(&self) -> Map<&str> {
        self.imports
            .iter()
            .map(|(id, proof)| (id.clone(), proof.candidate().reference.as_str()))
            .collect()
    }
}

impl Settings {
    pub(super) fn attach_model_authority(&mut self, db: &Store, home: Option<&Path>) -> Result<()> {
        self.allowed_model_licenses = db.model_licenses()?;
        if !self
            .bindings
            .values()
            .any(|b| matches!(b.endpoint, Endpoint::Local { .. }))
        {
            return Ok(());
        }
        let local = LocalModels::read(db)?;
        for binding in self.bindings.values_mut() {
            let Endpoint::Local { worker } = &mut binding.endpoint else {
                continue;
            };
            worker.imported = local.imports.get(&worker.model).cloned();
            if let Some(import) = &worker.imported
                && let Some(home) = home
            {
                if import.candidate().model.source.starts_with("hub:") {
                    trials::provenance(db, import.candidate())?;
                }
                let expected = home
                    .canonicalize()?
                    .join("models")
                    .join(&import.candidate().model.file);
                ensure!(
                    expected == worker.weights
                        && !expected.is_symlink()
                        && !home.join("models").is_symlink(),
                    "Imported weights must use the private cache on this node."
                );
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
fn models_folder(selected: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = selected {
        return Ok(path);
    }
    if let Some(path) = std::env::var_os("OLLAMA_MODELS").filter(|p| !p.is_empty()) {
        return Ok(path.into());
    }
    if let Some(home) = std::env::var_os("HOME") {
        let root = PathBuf::from(home).join(".ollama/models");
        if root.is_dir() {
            return Ok(root);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let path = PathBuf::from("/usr/share/ollama/.ollama/models");
        if path.is_dir() {
            return Ok(path);
        }
    }
    bail!("No local Ollama store found. Choose the models folder containing manifests and blobs.")
}

struct Capacity {
    memory: u64,
    reserve: u64,
    disk: u64,
    floor: u64,
    worker: PathBuf,
}

impl Capacity {
    fn check(&self, model: &Model, path: &Path) -> Result<bool> {
        ensure!(
            doctor::executable(&self.worker),
            "Install the Kithrail Rust inference worker before importing models."
        );
        let needed = u64::from(model.ram_mib);
        ensure!(
            needed + self.reserve <= self.memory,
            "Needs about {needed} MiB of RAM plus {} MiB reserved for this computer. This node has {} MiB. Choose smaller weights.",
            self.reserve,
            self.memory
        );
        let cached = path.try_exists()?;
        if cached {
            let meta = path.symlink_metadata()?;
            ensure!(
                meta.is_file() && meta.len() == model.bytes,
                "The cached weights have the wrong size or file type. Check the private model cache."
            );
        } else {
            let mib = model.bytes.div_ceil(MIB);
            ensure!(
                self.disk >= mib + self.floor,
                "Needs {mib} MiB of storage plus the {} MiB free space reserve. Only {} MiB is free. Make more space or select a smaller model.",
                self.floor,
                self.disk
            );
        }
        Ok(cached)
    }
}

impl Runtime {
    async fn ollama_capacity(&self, revision: &CancellationToken) -> Result<Capacity> {
        let settings = self.settings();
        Ok(Capacity {
            memory: self.installed_memory(revision).await?,
            reserve: u64::from(settings.contribution.min_free_mib),
            disk: kithrail_isolation::free_mib(&self.home)?,
            floor: u64::from(settings.limits().guest.min_free_mib),
            worker: std::env::current_exe()?.with_file_name("kithrail-model"),
        })
    }

    #[cfg(unix)]
    fn ollama_path(&self, candidate: &Candidate) -> Result<PathBuf> {
        if candidate.built_in {
            self.model_storage(&candidate.model)
        } else {
            let cache = self.home.join("models");
            ensure!(
                !cache.is_symlink(),
                "The private model cache cannot be a symlink"
            );
            Ok(cache.join(&candidate.model.file))
        }
    }

    #[cfg(unix)]
    pub(super) async fn ollama_terms(
        &self,
        library: Option<PathBuf>,
        reference: String,
        expected: String,
    ) -> Result<Value> {
        let root = models_folder(library)?;
        let files = tokio::task::spawn_blocking(move || {
            Library::open_at(&root)?.terms(&reference, &expected)
        })
        .await??;
        Ok(json!({"terms":files}))
    }

    #[cfg(unix)]
    pub(super) async fn inspect_ollama(&self, library: Option<PathBuf>) -> Result<Value> {
        let revision = self.state.lock().configuration.child_token();
        let root = models_folder(library)?;
        let entries = tokio::task::spawn_blocking(move || {
            Ok::<_, anyhow::Error>(Library::open_at(&root)?.scan())
        })
        .await??;
        let local = LocalModels::read(&self.db)?;
        let limits = self.ollama_capacity(&revision).await?;
        let mut out = Vec::new();
        let settings = self.settings();
        for mut entry in entries {
            let mut installed = false;
            if let Some(candidate) = &entry.candidate {
                let check = settings
                    .check_model(&candidate.model, None)
                    .and_then(|_| self.ollama_path(candidate))
                    .and_then(|p| limits.check(&candidate.model, &p));
                match check {
                    Ok(cached) => {
                        installed = cached
                            && (candidate.built_in
                                || local.imports.contains_key(&candidate.model.name));
                        if !installed
                            && !candidate.built_in
                            && local.imports.len() >= MAX_IMPORTS
                            && !local.imports.contains_key(&candidate.model.name)
                        {
                            entry.block(
                                "This node has reached its limit of 128 imported models.".into(),
                            );
                        }
                    }
                    Err(error) => entry.block(error.to_string()),
                }
            }
            let mut row = json!(entry);
            row["installed"] = json!(installed);
            out.push(row);
        }
        Ok(json!({"entries":out,"memory_mib":limits.memory,"free_mib":limits.disk}))
    }

    #[cfg(unix)]
    pub(super) async fn import_ollama(
        &self,
        library: Option<PathBuf>,
        reference: String,
        expected: String,
        accept_license: bool,
        quota_mib: Option<u32>,
    ) -> Result<Value> {
        ensure!(
            valid_hash(&expected),
            "Scan first and provide the exact model fingerprint"
        );
        let revision = self.state.lock().configuration.child_token();
        let progress = self.start_install("", 1, &revision)?;
        let root = models_folder(library)?;
        let selected =
            tokio::task::spawn_blocking(move || Library::open_at(&root)?.select(&reference))
                .await??;
        let candidate = selected.check(&expected, accept_license)?;
        let model = &candidate.model;
        self.settings().check_model(model, None)?;
        let limits = self.ollama_capacity(&revision).await?;
        let path = self.ollama_path(candidate)?;
        let cached = limits.check(model, &path)?;
        let quota = quota_mib.map_or(model.bytes, |n| u64::from(n) * MIB);
        ensure!(
            model.bytes <= quota,
            "The model exceeds your import allowance of {} MiB. It needs {} MiB.",
            quota / MIB,
            model.bytes.div_ceil(MIB)
        );
        let mut receipts: Receipts = self.db.local(RECEIPTS)?.unwrap_or_default();
        let key = model.name.clone();
        let builtin = candidate.built_in;
        ensure!(
            builtin || receipts.len() < MAX_IMPORTS || receipts.contains_key(&key),
            "This node has reached its limit of 128 imported models."
        );
        progress.model(1, model);
        progress.ollama(false);
        let cache = self.home.join("models");
        if builtin && cached {
            progress.received(model.bytes);
            tokio::select! {
                _=revision.cancelled()=>bail!("Import cancelled"),
                _=self.stop.cancelled()=>bail!("Node stopping"),
                result=model.verify(&path)=>result?,
            }
        } else {
            let signed = tokio::select! {
                _=self.stop.cancelled()=>bail!("Node stopping"),
                result=selected.import(self.db.identity(),(&expected,accept_license),&cache,quota,&revision,|n|progress.received(n))=>result?,
            };
            Authorized::verify(&signed, &self.db.identity().id())?;
            if !builtin {
                if let Some(known) = receipts.get(&key) {
                    let previous = &known.value.candidate.model;
                    let model = &signed.value.candidate.model;
                    ensure!(
                        previous.sha256 == model.sha256 && previous.license == model.license,
                        "A previous import for these weights has different license terms"
                    );
                    // Do not replace signed trial provenance when an owner
                    // imports the same bytes under another local tag.
                } else {
                    receipts.insert(key.clone(), signed);
                }
            }
        }
        progress.finalizing();
        {
            let _state = self.state.lock();
            ensure!(
                !revision.is_cancelled() && !self.stop.is_cancelled(),
                "Import cancelled"
            );
            if !builtin {
                self.db.set_local(RECEIPTS, &receipts)?;
            }
        }
        self.bump("");
        Ok(json!({"model":key,"reused":cached,"built_in":builtin,"verified":true}))
    }

    /// Explicit diagnostic with one bounded prompt and no project inputs.
    /// No identity, assignment, account, or permanent contribution changes.
    pub(super) async fn test_ollama(&self, name: &str) -> Result<Value> {
        let local = LocalModels::read(&self.db)?;
        let model = local
            .models
            .into_iter()
            .find(|m| m.name == name)
            .context("Import this model first")?;
        let revision = self.state.lock().configuration.child_token();
        let limits = self.ollama_capacity(&revision).await?;
        self.settings().check_model(&model, None)?;
        let path = self.model_storage(&model)?;
        ensure!(
            limits.check(&model, &path)?,
            "The weights are missing. Re-import the original model."
        );
        let progress = self.diagnostic_model(&revision, &model)?;
        let config = WorkerConfig {
            model: model.name,
            executable: limits.worker,
            weights: path,
            gpu: false,
            threads: std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4) as u16),
            imported: local.imports.get(name).cloned(),
        };
        let run = async {
            let mut worker = Worker::launch(&config, &revision).await?;
            let reply=worker.generate(&kithrail_inference::Prompt{
                system:"Respond only in the specified JSON format.".into(),
                prompt:"Return the status ready.".into(),max_tokens:32,
                schema:Some(json!({"type":"object","properties":{"status":{"type":"string","enum":["ready"]}},"required":["status"],"additionalProperties":false})),
            },&revision).await;
            worker.stop().await;
            let reply=reply.map_err(|_|anyhow::anyhow!("The Rust worker loaded the model but could not generate a structured chat reply. Choose a different tokenizer or chat model."))?;
            ensure!(
                serde_json::from_str::<Value>(&reply.text).ok() == Some(json!({"status":"ready"})),
                "The worker ran but this model did not produce the required structured response. Try another chat model."
            );
            Ok(
                json!({"model":name,"backend":"cpu","verified":true,"load_ms":worker.load_ms,"generation_ms":reply.millis,"tokens":reply.output}),
            )
        };
        let status = tokio::select! {
            biased;
            _=revision.cancelled()=>bail!("Model test interrupted. Check activity, power and memory limits."),
            _=self.stop.cancelled()=>bail!("Node stopping"),
            result=tokio::time::timeout(Duration::from_secs(240),run)=>result.context("Model test exceeded four minutes. Try a smaller model.")?,
        };
        drop(progress);
        status
    }
}
