//! A real two-file source snapshot embedded at build time. No checkout,
//! provider, external repository, or writable host input is needed to try it.
use super::*;
use sha1::{Digest, Sha1};

pub const SAMPLE_TITLE: &str = include_str!("../../../examples/boarding/OBJECTIVE.txt");
const FILES: [(&str, &[u8]); 2] = [
    (
        "boarding.py",
        include_bytes!("../../../examples/boarding/boarding.py"),
    ),
    (
        "check_boarding.py",
        include_bytes!("../../../examples/boarding/check_boarding.py"),
    ),
];

mod export;
pub use export::{example_basis, example_bundle, example_bundle_for};

fn initial_commit(tree: &[u8]) -> Vec<u8> {
    let actor = "Kithrail Example <sample@example.invalid> 1704067200 +0000";
    format!(
        "tree {}\nauthor {actor}\ncommitter {actor}\n\nBoarding policy\n",
        git_object("tree", tree)
    )
    .into_bytes()
}

pub fn example() -> Result<(ProjectSpec, Snapshot, Vec<Vec<u8>>)> {
    exercise(true)
}

// Older exercises must keep their original specification and evidence
// identities, including when exporting the bundle after a node upgrade.
fn exercise(monitored: bool) -> Result<(ProjectSpec, Snapshot, Vec<Vec<u8>>)> {
    exercise_for(monitored, &BTreeSet::new())
}

/// An opt-in rehearsal with the same two embedded inputs. Selecting services
/// changes the spec and signed snapshot, never the files or acceptance test.
pub fn team_example(providers: &BTreeSet<String>) -> Result<(ProjectSpec, Snapshot, Vec<Vec<u8>>)> {
    ensure!(
        !providers.is_empty(),
        "select at least one hosted provider for a team exercise"
    );
    exercise_for(true, providers)
}

fn exercise_for(
    monitored: bool,
    providers: &BTreeSet<String>,
) -> Result<(ProjectSpec, Snapshot, Vec<Vec<u8>>)> {
    ensure!(
        providers
            .iter()
            .all(|p| matches!(p.as_str(), "claude" | "codex" | "cursor"))
            && (monitored || providers.is_empty()),
        "unsupported example provider or check policy"
    );
    let mut index = Map::new();
    let mut tree = vec![];
    let mut block = vec![];
    for (path, content) in FILES {
        let file = File {
            repo: "demo".into(),
            path: path.into(),
            executable: false,
            oid: blob_hash(content),
            size: content.len() as u64,
        };
        tree.extend(format!("100644 {path}\0").as_bytes());
        tree.extend(hex::decode(&file.oid)?);
        index.insert(
            file.destination(),
            Entry {
                file,
                chunk: String::new(),
                offset: block.len() as u64,
            },
        );
        block.extend_from_slice(content);
    }
    // Encode a deterministic Git root commit. The integration test builds
    // the same tree with Git independently and checks the object ID.
    let commit = initial_commit(&tree);
    let mut spec = ProjectSpec::observe(
        "Valley Express",
        "Passengers may board a stopped train at their own station when its doors are open and a seat is free.",
    );
    if !providers.is_empty() {
        spec.name = "Valley Express · Provider trial".into();
        spec.allowed_providers.extend(providers.iter().cloned());
    }
    spec.repos.push(Repository {
        name: "demo".into(),
        branch: "main".into(),
        remote: "local/demo".into(),
        revision: git_object("commit", &commit),
        inputs: FILES.iter().map(|(path, _)| path.to_string()).collect(),
        writable: vec!["boarding.py".into()],
        excluded: vec![],
        generated: vec![],
    });
    spec.checks.push(Check {
        name: "boarding".into(),
        repo: "demo".into(),
        argv: vec!["python3".into(), "-B".into(), "check_boarding.py".into()],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    });
    if monitored {
        spec.protected_paths.push("demo/check_boarding.py".into());
    }
    spec.toolchains.insert("python3".into(), "3.12.16".into());
    spec.check()?;
    let chunk = blake3::hash(&block).to_hex().to_string();
    for entry in index.values_mut() {
        entry.chunk = chunk.clone();
    }
    let archive = Archive {
        version: 1,
        spec: digest(&spec),
        index,
    };
    let manifest = serde_json::to_vec(&archive)?;
    let snapshot = Snapshot {
        spec: archive.spec.clone(),
        manifest: blake3::hash(&manifest).to_hex().to_string(),
        chunks: archive.chunks(),
        bytes: block.len() as u64,
    };
    Ok((spec, snapshot, vec![block, manifest]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn sample_matches_git_without_a_checkout() -> Result<()> {
        let (spec, snapshot, objects) = example()?;
        let root = tempfile::tempdir()?;
        for (path, content) in FILES {
            std::fs::write(root.path().join(path), content)?;
        }
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["add", "boarding.py", "check_boarding.py"],
            vec!["commit", "-qm", "Boarding policy"],
        ] {
            let result = tokio::process::Command::new("/usr/bin/git")
                .env_clear()
                .env("HOME", root.path())
                .env("PATH", "/usr/bin:/bin")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_DATE", "1704067200 +0000")
                .env("GIT_COMMITTER_DATE", "1704067200 +0000")
                .args([
                    "-c",
                    "user.name=Kithrail Example",
                    "-c",
                    "user.email=sample@example.invalid",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .current_dir(root.path())
                .output()
                .await?;
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        let tree = Tree::open(
            &spec,
            &Map::from([("demo".into(), root.path().to_owned())]),
            snapshot.bytes,
        )
        .await?;
        let archive = tree
            .archive(|data| Ok(blake3::hash(data).to_hex().to_string()))
            .await?;
        assert_eq!(serde_json::to_vec(&archive)?, objects[1]);
        assert_eq!(tree.total, snapshot.bytes);
        assert!(!spec.publish && !editable(&spec, &spec.repos[0], "check_boarding.py"));
        Ok(())
    }
}
