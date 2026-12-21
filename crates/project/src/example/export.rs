//! Emit a stand-alone, two-commit bundle for the built-in exercise. No
//! repository from the host is opened, and no file is checked out or run.
//! Layout follows gitformat-bundle v2 and gitformat-pack (no deltas).
use super::*;
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;

fn original(spec: &ProjectSpec) -> Result<Option<(ProjectSpec, Snapshot)>> {
    if !spec.allowed_providers.contains("local")
        || spec.repos.len() != 1
        || spec.repos[0].remote != "local/demo"
        || spec.publish
    {
        return Ok(None);
    }
    let mut hosted = spec.allowed_providers.clone();
    hosted.remove("local");
    if !hosted
        .iter()
        .all(|p| matches!(p.as_str(), "claude" | "codex" | "cursor"))
        || (!hosted.is_empty() && spec.protected_paths.is_empty())
    {
        return Ok(None);
    }
    let (basis, snapshot, _) = exercise_for(!spec.protected_paths.is_empty(), &hosted)?;
    Ok(Some((basis, snapshot)))
}

pub fn example_basis(view: &View) -> Result<Option<ProjectSpec>> {
    if view.spec.repos.len() != 1 || view.publication_order.len() > 1 {
        return Ok(None);
    }
    let Some((base, snapshot)) = original(&view.spec)? else {
        return Ok(None);
    };
    if view.snapshot.as_ref() != Some(&snapshot) {
        return Ok(None);
    }
    let mut expected = base.clone();
    if let Some(id) = view.publication_order.first() {
        let Some(c) = view.candidates.get(id) else {
            return Ok(None);
        };
        let [receipt] = c.adopted.as_slice() else {
            return Ok(None);
        };
        if receipt.repo != "demo" || receipt.base != base.repos[0].revision {
            return Ok(None);
        }
        expected.repos[0].revision = receipt.commit.clone();
    }
    Ok((view.spec == expected).then_some(base))
}

fn tree(boarding: &[u8]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for (path, body) in [(FILES[0].0, boarding), FILES[1]] {
        bytes.extend(format!("100644 {path}\0").as_bytes());
        bytes.extend(hex::decode(blob_hash(body))?);
    }
    Ok(bytes)
}

fn packed(out: &mut Vec<u8>, kind: u8, body: &[u8]) -> Result<()> {
    let mut size = body.len();
    let mut byte = (kind << 4) | (size & 15) as u8;
    size >>= 4;
    while size > 0 {
        out.push(byte | 128);
        byte = (size & 127) as u8;
        size >>= 7;
    }
    out.push(byte);
    let mut encoder = ZlibEncoder::new(out, Compression::fast());
    encoder.write_all(body)?;
    encoder.finish()?;
    Ok(())
}

pub fn example_bundle(set: &ChangeSet) -> Result<(ExternalCommit, Vec<u8>)> {
    let (mut base, _, _) = example()?;
    if set.spec != digest(&base) {
        base = exercise(false)?.0;
    }
    example_bundle_for(&base, set)
}

pub fn example_bundle_for(
    spec: &ProjectSpec,
    set: &ChangeSet,
) -> Result<(ExternalCommit, Vec<u8>)> {
    let (base, _) = original(spec)?.context("unknown example specification")?;
    ensure!(&base == spec, "expected the original example inputs");
    set.validate(&base, &set.task)?;
    let [change] = set.changes.as_slice() else {
        anyhow::bail!("expected one exercise change")
    };
    let before = FILES[0].1;
    let after = change.bytes()?.context("boarding source is missing")?;
    ensure!(
        change.path == FILES[0].0
            && !change.executable
            && change.producer.is_none()
            && change.before.as_ref() == Some(&blob_hash(before))
            && after != before
            && after != FILES[1].1,
        "the change does not match the example"
    );
    let old_tree = tree(before)?;
    let root = initial_commit(&old_tree);
    let parent = git_object("commit", &root);
    ensure!(
        parent == base.repos[0].revision,
        "unexpected exercise version"
    );
    let new_tree = tree(&after)?;
    let tree_id = git_object("tree", &new_tree);
    let actor = "Kithrail Example <sample@example.invalid> 1704067201 +0000";
    let fix = format!(
        "tree {tree_id}\nparent {parent}\nauthor {actor}\ncommitter {actor}\n\nApply reviewed boarding rule\n"
    );
    let commit = git_object("commit", fix.as_bytes());
    let mut bundle = format!(
        "# v2 git bundle\n{commit} HEAD\n{commit} refs/heads/main\n{parent} refs/heads/baseline\n\n"
    )
    .into_bytes();
    let start = bundle.len();
    let entries = [
        (3, before),
        (3, FILES[1].1),
        (3, &after),
        (2, &old_tree),
        (1, &root),
        (2, &new_tree),
        (1, fix.as_bytes()),
    ];
    bundle.extend(b"PACK");
    bundle.extend(2u32.to_be_bytes());
    bundle.extend((entries.len() as u32).to_be_bytes());
    for (kind, body) in entries {
        packed(&mut bundle, kind, body)?;
    }
    bundle.extend(Sha1::digest(&bundle[start..]));
    Ok((
        ExternalCommit {
            repo: "demo".into(),
            base: parent,
            commit,
            tree: tree_id,
        },
        bundle,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn clone_exercise_bundle_and_check_both_git_trees() -> Result<()> {
        let (spec, _, _) = example()?;
        let content = b"# test fixture\n";
        let mut set = ChangeSet {
            version: 1,
            task: "t".into(),
            spec: digest(&spec),
            bases: spec.revisions(),
            summary: "Exercise the two-commit bundle.".into(),
            changes: vec![Change {
                repo: "demo".into(),
                path: "boarding.py".into(),
                before: Some(blob_hash(FILES[0].1)),
                executable: false,
                data: Some(kithrail_protocol::b64(content)),
                producer: None,
            }],
        };
        let (receipt, bytes) = example_bundle(&set)?;
        for monitored in [true, false] {
            let (basis, snapshot, _) = exercise(monitored)?;
            let view = View {
                spec: basis.clone(),
                snapshot: Some(snapshot),
                ..View::default()
            };
            assert_eq!(example_basis(&view)?, Some(basis.clone()));
            let mut previous = set.clone();
            previous.spec = digest(&basis);
            assert_eq!(example_bundle(&previous)?.1, bytes);
        }
        for selected in [
            ["codex", "claude", "cursor"],
            ["cursor", "cursor", "cursor"],
        ] {
            let providers = selected.map(str::to_owned).into();
            let (basis, snapshot, _) = team_example(&providers)?;
            let mut view = View {
                spec: basis.clone(),
                snapshot: Some(snapshot),
                ..View::default()
            };
            assert_eq!(example_basis(&view)?, Some(basis.clone()));
            assert!(example_bundle_for(&basis, &set).is_err());
            let mut mixed = set.clone();
            mixed.spec = digest(&basis);
            assert_eq!(example_bundle_for(&basis, &mixed)?.1, bytes);
            view.spec.allowed_providers.remove("cursor");
            assert!(example_basis(&view)?.is_none());
            view.spec = basis;
            view.spec.protected_paths.clear();
            assert!(example_basis(&view)?.is_none());
            assert!(example_bundle_for(&view.spec, &mixed).is_err());
        }
        let tmp = tempfile::tempdir()?;
        std::fs::write(tmp.path().join("result.bundle"), &bytes)?;
        let git = |args: &[&str]| -> Result<Vec<u8>> {
            let out = Command::new("/usr/bin/git")
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", tmp.path())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "transfer.fsckObjects=true",
                ])
                .args(args)
                .current_dir(tmp.path())
                .output()?;
            ensure!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            Ok(out.stdout)
        };
        git(&["clone", "--bare", "result.bundle", "review"])?;
        git(&["-C", "review", "fsck", "--strict"])?;
        for (name, expected) in [
            ("HEAD", receipt.commit),
            ("HEAD^", receipt.base.clone()),
            ("HEAD^{tree}", receipt.tree),
            ("baseline", receipt.base),
        ] {
            assert_eq!(
                String::from_utf8(git(&["-C", "review", "rev-parse", name])?)?.trim(),
                expected
            );
        }
        for (name, expected) in [
            ("main:boarding.py", content.as_slice()),
            ("baseline:boarding.py", FILES[0].1),
            ("main:check_boarding.py", FILES[1].1),
        ] {
            assert_eq!(git(&["-C", "review", "cat-file", "blob", name])?, expected);
        }
        assert_eq!(example_bundle(&set)?.1, bytes);
        set.changes[0].path = "check_boarding.py".into();
        assert!(example_bundle(&set).is_err());
        set.changes[0].path = "boarding.py".into();
        set.changes[0].before = None;
        assert!(example_bundle(&set).is_err());
        Ok(())
    }
}
