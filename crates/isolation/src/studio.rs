//! Source-first Studio workflow. Only the reviewed exporter can generate
//! managed outputs. Every validator and reviewer independently reconstructs
//! the plan from source and compares all changed bytes and manifest records.
use super::*;
use kithrail_project::{Change, ChangeSet, MAX_BODY, Tree, allowed, blob_hash, within};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn is_source(c: &Change) -> bool {
    c.producer.is_none() || c.producer.as_deref() == Some(kithrail_protocol::prop::TOOL)
}

const SOURCE: &str = "game.shared";
const DEST: &str = "game.godot";
const MANIFEST: &str = "shared-export.json";
fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(super) fn permitted(spec: &ProjectSpec, method: &str) -> bool {
    spec.tools.iter().any(|x| x == method)
        && spec.git_metadata.contains(SOURCE)
        && spec.git_metadata.contains(DEST)
        && spec.toolchains.get("studio").is_some_and(|version| {
            spec.repos
                .iter()
                .any(|r| r.name == SOURCE && r.revision == *version)
        })
}

fn selection(tree: &Tree, cs: &ChangeSet) -> Result<Option<(&'static str, Value)>> {
    if !tree.spec.toolchains.contains_key("studio") {
        return Ok(None);
    }
    let mut code = false;
    let mut ids = BTreeSet::new();
    for file in cs
        .changes
        .iter()
        .filter(|c| c.repo == SOURCE && is_source(c))
    {
        let Some(path) = file.path.strip_prefix("src/") else {
            continue;
        };
        if path.starts_with("rust/") {
            code = true;
        } else if let Some((id, part)) = path.rsplit_once('/')
            && part.starts_with("asset.")
        {
            ensure!(
                relative(id) && !id.starts_with('.'),
                "invalid Studio asset selector"
            );
            ids.insert(id);
        }
    }
    if !code && ids.is_empty() {
        return Ok(None);
    }
    let name = if ids.is_empty() {
        "export_shared_code"
    } else {
        "export_assets"
    };
    ensure!(
        ["plan_export", name, "validate_export"]
            .iter()
            .all(|m| permitted(&tree.spec, m)),
        "missing Studio export authorization or provenance"
    );
    Ok(Some((name, json!({"shared_code":code,"asset_ids":ids}))))
}

fn generated(tree: &Tree, path: &str, method: &str, bytes: Vec<u8>) -> Result<Option<Change>> {
    let dest = tree
        .spec
        .repos
        .iter()
        .find(|r| r.name == DEST)
        .context("missing receiving game")?;
    ensure!(
        allowed(dest, path) && within(path, &dest.generated),
        "unapproved Studio destination"
    );
    let basis = tree.files.get(&format!("{DEST}/{path}"));
    ensure!(
        basis.is_none_or(|f| !f.executable),
        "unexpected executable Studio output"
    );
    if basis.is_some_and(|f| blob_hash(&bytes) == f.oid) {
        return Ok(None);
    }
    Ok(Some(Change {
        repo: DEST.into(),
        path: path.into(),
        before: basis.map(|f| f.oid.clone()),
        executable: false,
        data: Some(b64(&bytes)),
        producer: Some(method.into()),
    }))
}

impl Session {
    /// Authors can submit only source edits. The broker alone assigns producers.
    pub async fn prepare_change(
        &mut self,
        tree: &Tree,
        task: &str,
        cs: &mut ChangeSet,
    ) -> Result<()> {
        ensure!(
            cs.changes.iter().all(|f| f.producer.is_none()),
            "managed changes require regeneration"
        );
        cs.validate_sources(tree).await?;
        self.apply_source(tree, task, cs).await?;
        let props = self.props(tree, cs).await?;
        cs.changes.extend(props);
        cs.validate(&tree.spec, task)?;
        cs.compare(tree)?;
        let generated = self.regenerate(tree, cs).await?;
        cs.changes.extend(generated);
        cs.validate(&tree.spec, task)?;
        cs.compare(tree)
    }
    pub async fn apply(&mut self, tree: &Tree, task: &str, cs: &ChangeSet) -> Result<()> {
        cs.validate_sources(tree).await?;
        self.apply_source(tree, task, cs).await?;
        let props = self.props(tree, cs).await?;
        ensure!(
            cs.changes
                .iter()
                .filter(|c| c.producer.as_deref() == Some(kithrail_protocol::prop::TOOL))
                .eq(props.iter()),
            "prop output differs from candidate"
        );
        let generated = self.regenerate(tree, cs).await?;
        ensure!(
            cs.changes
                .iter()
                .filter(|c| !is_source(c))
                .eq(generated.iter()),
            "Studio output differs from candidate"
        );
        Ok(())
    }
    async fn studio(&mut self, spec: &ProjectSpec, method: &str, args: &Value) -> Result<Value> {
        ensure!(
            permitted(spec, method)
                && matches!(
                    method,
                    "plan_export" | "export_shared_code" | "export_assets" | "validate_export"
                ),
            "unapproved Studio method"
        );
        let input = serde_json::to_string(args)?;
        ensure!(input.len() <= 65536, "excessive Studio request");
        // The CLI calls the same Studio export library as the graphical MCP
        // bridge. Build it from the immutable approved source in the guest.
        // No model-selected command or argument is interpolated into shell text.
        let script = r#"set -eu
mkdir -p ../.studio
export CARGO_TARGET_DIR=/work/.home/exporter
export CARGO_PROFILE_DEV_DEBUG=0
cargo run --quiet --locked --offline --manifest-path viewer/rust/export/Cargo.toml -- \
  --viewer viewer "$1" "$2" >../.studio/report.json
"#;
        let argv = vec![
            "/bin/sh".into(),
            "-c".into(),
            script.into(),
            "studio".into(),
            method.into(),
            input,
        ];
        let Reply::Check {
            code,
            stderr,
            truncated,
            ..
        } = self
            .send(Request::Check {
                cwd: SOURCE.into(),
                argv,
            })
            .await?
        else {
            bail!("missing Studio process report")
        };
        ensure!(
            code == 0 && !truncated,
            "Studio {method} failed. {}",
            stderr
                .chars()
                .rev()
                .take(1500)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        );
        let raw = self.read(".studio/report.json", 16 * 1024 * 1024).await?;
        let result: Value = serde_json::from_slice(&raw)?;
        ensure!(result["ok"] == true, "Studio did not confirm {method}");
        Ok(result)
    }
    pub async fn inspect_studio(
        &mut self,
        spec: &ProjectSpec,
        method: &str,
        args: &Value,
    ) -> Result<Value> {
        ensure!(
            matches!(method, "plan_export" | "validate_export"),
            "unapproved Studio query"
        );
        if method == "validate_export" {
            ensure!(args == &json!({}), "validation accepts no arguments");
        } else {
            let params = args.as_object().context("invalid selection")?;
            ensure!(
                params
                    .keys()
                    .all(|k| matches!(k.as_str(), "asset_ids" | "shared_code" | "category")),
                "invalid selector"
            );
        }
        self.inspected = true;
        self.studio(spec, method, args).await
    }
    async fn regenerate(&mut self, tree: &Tree, cs: &ChangeSet) -> Result<Vec<Change>> {
        let Some((method, selector)) = selection(tree, cs)? else {
            return Ok(vec![]);
        };
        let dest = tree
            .spec
            .repos
            .iter()
            .find(|r| r.name == DEST)
            .context("missing receiving game")?;
        let plan = self.studio(&tree.spec, "plan_export", &selector).await?;
        let id = plan["plan_id"].as_str().context("missing Studio plan")?;
        ensure!(
            kithrail_core::valid_hash(id)
                && plan["conflicts"] == json!([])
                && plan["selection"] == selector,
            "invalid, conflicting or different Studio plan"
        );
        let files = plan["files"]
            .as_object()
            .context("invalid Studio output list")?;
        ensure!(
            !files.is_empty() && files.len() <= 32768,
            "unbounded Studio plan"
        );
        let mut reader = tree.reader();
        let manifest_path = format!("{DEST}/{MANIFEST}");
        let mut records: BTreeMap<String, Value> = if tree.files.contains_key(&manifest_path) {
            let old: Value = serde_json::from_slice(&reader.read(&manifest_path).await?)?;
            ensure!(old["export_version"] == 1, "unknown export format");
            serde_json::from_value(old["files"].clone())?
        } else {
            BTreeMap::new()
        };
        let mut dirty = BTreeSet::new();
        let mut exported = BTreeSet::new();
        for (path, item) in files {
            ensure!(
                allowed(dest, path)
                    && within(path, &dest.generated)
                    && (path.starts_with("rust/shared/") || path.starts_with("assets/shared/")),
                "invalid export path"
            );
            let next = &item["next"];
            let source = next["source"].as_str().context("invalid export source")?;
            let key = format!("{SOURCE}/src/{source}");
            ensure!(
                relative(source)
                    && next["source_revision"] == cs.bases[SOURCE]
                    && next["source_dirty"].is_boolean(),
                "invalid Studio revision"
            );
            if let Some(edit) = cs
                .changes
                .iter()
                .find(|c| c.destination() == key && is_source(c))
            {
                let data = edit.bytes()?.context("removed Studio source")?;
                ensure!(
                    next["source_dirty"] == true && next["source_sha256"] == sha(&data),
                    "source provenance mismatch"
                );
                exported.insert(edit.path.clone());
            } else {
                ensure!(
                    tree.files.contains_key(&key) && next["source_dirty"] == false,
                    "unapproved Studio input"
                );
            }
            let hash = next["output_sha256"]
                .as_str()
                .context("missing Studio output digest")?;
            ensure!(
                kithrail_core::valid_hash(hash),
                "invalid Studio output digest"
            );
            match item["status"].as_str() {
                Some("unchanged") => ensure!(
                    item["before"] == hash && tree.files.contains_key(&format!("{DEST}/{path}")),
                    "unchanged output missing"
                ),
                Some("create" | "restore_missing" | "update") => {
                    let previous = format!("{DEST}/{path}");
                    if tree.files.contains_key(&previous) {
                        ensure!(
                            item["before"] == sha(&reader.read(&previous).await?),
                            "different Studio base"
                        );
                    } else {
                        ensure!(item["before"].is_null(), "unavailable Studio base");
                    }
                    dirty.insert(path.clone());
                }
                _ => bail!("unresolved Studio conflict"),
            }
            records.insert(path.clone(), next.clone());
        }
        ensure!(
            cs.changes
                .iter()
                .filter(|c| c.repo == SOURCE
                    && c.path.starts_with("src/")
                    && is_source(c)
                    && !(tree
                        .spec
                        .tools
                        .iter()
                        .any(|t| t == kithrail_protocol::prop::TOOL)
                        && c.path.ends_with("/prop.kithrail.json")))
                .all(|c| exported.contains(&c.path)),
            "Studio plan omitted a changed source"
        );
        let request = if method == "export_shared_code" {
            json!({"plan_id":id})
        } else {
            let mut v = selector;
            v["plan_id"] = json!(id);
            v
        };
        let receipt = self.studio(&tree.spec, method, &request).await?;
        ensure!(
            receipt["plan_id"] == id
                && receipt["manifest"] == MANIFEST
                && receipt["files"] == files.len(),
            "Studio applied a different plan"
        );
        let check = self
            .studio(&tree.spec, "validate_export", &json!({}))
            .await?;
        ensure!(
            check["manifest_present"] == true && check["dependency_errors"] == json!({}),
            "incomplete Studio verification"
        );
        let mut changes = vec![];
        let mut remaining = MAX_BODY;
        for path in dirty {
            let data = self.read(&format!("{DEST}/{path}"), remaining).await?;
            remaining -= data.len();
            ensure!(
                records[&path]["output_sha256"] == sha(&data)
                    && check["files"][&path] == "exported",
                "exported payload mismatch"
            );
            if let Some(change) = generated(tree, &path, method, data)? {
                changes.push(change);
            }
        }
        let bytes = self.read(&manifest_path, remaining).await?;
        let updated: Value = serde_json::from_slice(&bytes)?;
        ensure!(
            updated == json!({"export_version":1,"files":records}),
            "Studio changed unrelated manifest entries"
        );
        if let Some(change) = generated(tree, MANIFEST, method, bytes)? {
            changes.push(change);
        }
        Ok(changes)
    }
}
