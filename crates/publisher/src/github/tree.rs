//! Verify the exact proposed Git tree against the full base, including
//! paths that were never disclosed to an execution node. Only the publisher
//! reads directory metadata. Untouched subtrees stay opaque object IDs.
use super::*;
use kithrail_project::{Change, blob_hash, git_tree_hash};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
struct Entry {
    mode: String,
    oid: Id,
}
type Entries = BTreeMap<String, Entry>;

#[derive(Default)]
struct Directory<'a> {
    files: Vec<(&'a str, &'a Change)>,
    children: BTreeMap<&'a str, &'a str>,
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn plan<'a>(r: &Repository, changes: &'a ChangeSet) -> Result<BTreeMap<&'a str, Directory<'a>>> {
    let mut dirs = BTreeMap::<_, Directory>::new();
    for change in changes.changes.iter().filter(|c| c.repo == r.name) {
        ensure!(relative(&change.path), "invalid repository path");
        let (mut dir, name) = split(&change.path);
        dirs.entry(dir).or_default().files.push((name, change));
        while !dir.is_empty() {
            let (parent, name) = split(dir);
            if dirs
                .entry(parent)
                .or_default()
                .children
                .insert(name, dir)
                .is_some()
            {
                break;
            }
            dir = parent;
        }
    }
    ensure!(!dirs.is_empty(), "empty Git selection");
    Ok(dirs)
}

fn tree_hash(entries: &Entries) -> Result<Id> {
    git_tree_hash(
        entries
            .iter()
            .map(|(name, e)| (name.as_str(), e.mode.as_str(), e.oid.as_str())),
    )
}

fn parse_tree(value: &Value, expected: &str) -> Result<Entries> {
    ensure!(
        value["truncated"] == false && value["sha"] == expected,
        "incomplete or unexpected Git directory"
    );
    let mut entries = Entries::new();
    for row in value["tree"]
        .as_array()
        .context("missing Git tree entries")?
    {
        let name = row["path"].as_str().context("missing Git entry name")?;
        let mode = row["mode"].as_str().context("missing Git file mode")?;
        let kind = match mode {
            "040000" => "tree",
            "160000" => "commit",
            "120000" | "100644" | "100755" => "blob",
            _ => bail!("unsupported Git mode"),
        };
        ensure!(row["type"] == kind, "Git entry type does not match mode");
        let item = Entry {
            mode: mode.into(),
            oid: sha(&row["sha"])?,
        };
        ensure!(
            entries.insert(name.into(), item).is_none(),
            "duplicate Git name"
        );
    }
    ensure!(
        tree_hash(&entries)? == expected,
        "Git directory does not match base"
    );
    Ok(entries)
}

impl<'a> Directory<'a> {
    fn apply(
        &self,
        entries: &mut Entries,
        bases: &mut BTreeMap<&'a str, Option<Id>>,
    ) -> Result<()> {
        // Check collisions before editing. A deletion and a case-only
        // addition in the same proposal must not bypass the check.
        let mut names = std::collections::BTreeSet::new();
        for key in entries.keys() {
            names.insert(key.to_ascii_lowercase());
        }
        for (name, child) in &self.children {
            let original = entries.get(*name);
            if let Some(row) = original {
                ensure!(
                    row.mode == "040000",
                    "a proposed parent path is not a directory"
                );
            } else {
                ensure!(
                    names.insert(name.to_ascii_lowercase()),
                    "ambiguous parent directory"
                );
            }
            bases.insert(child, original.map(|e| e.oid.clone()));
        }
        for &(name, change) in &self.files {
            ensure!(
                !self.children.contains_key(name),
                "conflicting file and directory"
            );
            let mode = if change.executable {
                "100755"
            } else {
                "100644"
            };
            match (&change.before, entries.get(name)) {
                (Some(before), Some(entry)) => ensure!(
                    &entry.oid == before && entry.mode == mode,
                    "base file or mode differs from the reviewed input"
                ),
                (None, None) => ensure!(
                    names.insert(name.to_ascii_lowercase()),
                    "ambiguous new file"
                ),
                _ => bail!("reviewed path differs from the full repository tree"),
            }
            if let Some(bytes) = change.bytes()? {
                entries.insert(
                    name.to_owned(),
                    Entry {
                        mode: mode.into(),
                        oid: blob_hash(&bytes),
                    },
                );
            } else {
                ensure!(entries.remove(name).is_some(), "missing deletion target");
            }
        }
        Ok(())
    }
}

/// Sort order puts a directory before all its descendants. Fold in
/// reverse, removing empty directories just as Git would.
fn finish(mut layers: BTreeMap<&str, Entries>) -> Result<Id> {
    while let Some((dir, entries)) = layers.pop_last() {
        if dir.is_empty() {
            return tree_hash(&entries);
        }
        let (parent, name) = split(dir);
        let above = layers.get_mut(parent).context("missing parent directory")?;
        if entries.is_empty() {
            above.remove(name);
        } else {
            above.insert(
                name.to_owned(),
                Entry {
                    mode: "040000".into(),
                    oid: tree_hash(&entries)?,
                },
            );
        }
    }
    bail!("missing Git root")
}

impl GitHub {
    pub(super) async fn reviewed_tree(
        &self,
        r: &Repository,
        changes: &ChangeSet,
    ) -> Result<(Id, Id)> {
        let base = self
            .read(r, &format!("/git/commits/{}", r.revision))
            .await?;
        ensure!(base["sha"] == r.revision, "unexpected base commit");
        let root = sha(&base["tree"]["sha"])?;
        let mut bases = BTreeMap::from([("", Some(root.clone()))]);
        let mut layers = BTreeMap::new();
        let mut used = 0;
        for (dir, selection) in plan(r, changes)? {
            let mut entries =
                if let Some(oid) = bases.remove(dir).context("missing directory basis")? {
                    let data = self.read(r, &format!("/git/trees/{oid}")).await?;
                    parse_tree(&data, &oid)?
                } else {
                    Entries::new()
                };
            selection.apply(&mut entries, &mut bases)?;
            // Bound retained metadata across the whole repository. Each
            // individual API response is also limited by the transport.
            used += entries.keys().map(|s| s.len() + 192).sum::<usize>();
            ensure!(
                used <= 64 * 1024 * 1024,
                "directory metadata exceeds publisher memory limit"
            );
            layers.insert(dir, entries);
        }
        Ok((root, finish(layers)?))
    }
}

pub(super) fn confirm_head(head: &Value, expected: &str, base: &str) -> Result<Id> {
    ensure!(
        head["tree"]["sha"] == expected
            && head["parents"].as_array().is_some_and(|p| p.len() == 1)
            && head["parents"][0]["sha"] == base,
        "candidate tree or parent differs from review"
    );
    sha(&head["sha"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::{fs, path::Path, process::Command};

    fn git(root: &Path, args: &[&str]) -> Result<String> {
        let output = Command::new("git")
            .current_dir(root)
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", root)
            .env("PATH", "/usr/bin:/bin")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .output()?;
        ensure!(output.status.success(), "disposable Git fixture failed");
        Ok(String::from_utf8(output.stdout)?
            .trim_end_matches('\n')
            .into())
    }

    fn change(path: &str, before: Option<&[u8]>, data: Option<&[u8]>) -> Change {
        Change {
            repo: "demo".into(),
            path: path.into(),
            before: before.map(blob_hash),
            data: data.map(|d| STANDARD.encode(d)),
            executable: false,
            producer: None,
        }
    }

    #[test]
    fn prediction_matches_git_and_preserves_undisclosed_subtrees() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        git(root, &["init", "-q", "-b", "main"])?;
        fs::create_dir_all(root.join("src/internal"))?;
        fs::create_dir_all(root.join("src/old"))?;
        fs::write(root.join("src/internal/value"), "kept")?;
        fs::write(root.join("src/old/text"), "obsolete")?;
        fs::write(root.join("src/item"), "first")?;
        // The directory must sort after src.txt in the encoded Git tree.
        fs::write(root.join("src.txt"), "unrelated")?;
        git(root, &["add", "."])?;
        let base = git(root, &["write-tree"])?;
        let repo: Repository = serde_json::from_value(json!({
            "name":"demo", "remote":"fixture/app", "branch":"main", "revision":"1".repeat(40)
        }))?;
        let predict =
            |changes| -> Result<Id> {
                let spec = ChangeSet {
                    version: 1,
                    task: "proposal".into(),
                    spec: "0".repeat(64),
                    bases: Map::new(),
                    summary: "Test change".into(),
                    changes,
                };
                let mut bases = BTreeMap::from([("", Some(base.clone()))]);
                let mut layers = BTreeMap::new();
                for (dir, selection) in plan(&repo, &spec)? {
                    ensure!(dir != "src/internal", "unrelated subtree read");
                    let mut entries =
                        if let Some(oid) = bases.remove(dir).unwrap() {
                            let raw = git(root, &["ls-tree", "-z", &oid])?;
                            let rows = raw.split_terminator('\0').map(|row|{
                        let (meta, name) = row.split_once('\t').unwrap();
                        let parts = meta.split(' ').collect::<Vec<_>>();
                        json!({"path":name,"mode":parts[0],"type":parts[1],"sha":parts[2]})
                    }).collect::<Vec<_>>();
                            parse_tree(&json!({"tree":rows,"sha":oid,"truncated":false}), &oid)?
                        } else {
                            Entries::new()
                        };
                    selection.apply(&mut entries, &mut bases)?;
                    layers.insert(dir, entries);
                }
                finish(layers)
            };
        for wrong in [
            change("src/internal", None, Some(b"replace directory")),
            change("src/INTERNAL/new", None, Some(b"alias")),
            change("src/item/nested", None, Some(b"file as parent")),
            change("src/item", Some(b"wrong"), None),
            change("src/item", None, Some(b"already there")),
            change("src/new", Some(b"missing"), None),
        ] {
            assert!(predict(vec![wrong]).is_err());
        }
        let expected = predict(vec![
            change("src/old/text", Some(b"obsolete"), None),
            change("src/item", Some(b"first"), Some(b"second")),
            change("src/new/folder/extra", None, Some(b"new")),
        ])?;
        fs::remove_file(root.join("src/old/text"))?;
        fs::write(root.join("src/item"), "second")?;
        fs::create_dir_all(root.join("src/new/folder"))?;
        fs::write(root.join("src/new/folder/extra"), "new")?;
        git(root, &["add", "-A"])?;
        assert_eq!(git(root, &["write-tree"])?, expected);
        fs::write(root.join("src/internal/value"), "unexpected")?;
        git(root, &["add", "."])?;
        assert_ne!(git(root, &["write-tree"])?, expected);
        Ok(())
    }

    #[test]
    fn refuses_incomplete_or_inconsistent_metadata() -> Result<()> {
        let hash = blob_hash(b"hello");
        let id = git_tree_hash([("example", "100755", hash.as_str())])?;
        let item = json!({"path":"example","mode":"100755","type":"blob","sha":hash});
        let mut data = json!({"truncated":false,"sha":id,"tree":[item]});
        assert_eq!(parse_tree(&data, &id)?.len(), 1);
        data["truncated"] = json!(true);
        assert!(parse_tree(&data, &id).is_err());
        data["truncated"] = json!(false);
        data["tree"][0]["mode"] = json!("100644");
        assert!(parse_tree(&data, &id).is_err());
        data["tree"] = json!([item, item]);
        assert!(parse_tree(&data, &id).is_err());
        data["tree"] = json!([]);
        assert!(parse_tree(&data, &id).is_err());
        Ok(())
    }
}
