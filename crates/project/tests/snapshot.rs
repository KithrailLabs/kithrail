use anyhow::{Result, ensure};
use kithrail_core::*;
use kithrail_project::*;
use std::{fs, process::Command, sync::Arc};
fn git(dir: &std::path::Path, args: &[&str]) -> Result<String> {
    let out = Command::new("/usr/bin/git")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .env_clear()
        .env("HOME", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(args)
        .current_dir(dir)
        .output()?;
    ensure!(out.status.success(), "fixture Git failed");
    Ok(String::from_utf8(out.stdout)?.trim().into())
}
#[tokio::test]
async fn immutable_and_selective() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"])?;
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("src/managed"))?;
    fs::write(root.join("src/managed/one"), "managed")?;
    let private = [
        "src/.env",
        "src/Lab.private.json",
        "src/.kithrail-preview/profile",
        "src/Claude-Code-Login/backups/profile",
        "src/.claude.json",
        "src/.claude.json.backup.1",
        "src/.kube/config",
        "src/.docker/config.json",
        "src/organization.sqlite-shm",
        "src/id_ed25519_sk",
        "src/.DS_Store",
        "src/credentials.toml",
        "src/.cache/platform_credentials.json",
        "src/team.recovery",
        "src/access.keychain",
        "src/team.kithrail-db",
        "src/developer.mobileprovision",
        "src/game-preview.json",
    ];
    for path in private {
        let dst = root.join(path);
        fs::create_dir_all(dst.parent().unwrap())?;
        fs::write(dst, "sensitive")?;
    }
    // Ordinary code with similar words is still eligible.
    for path in [
        "src/credentials.rs",
        "src/claude-code/src/lib.rs",
        "src/recovery.rs",
        "src/secrets_test.rs",
        "src/config.json",
    ] {
        assert!(!sensitive(path));
    }
    fs::write(root.join("src/main.rs"), "fn train() {}\n")?;
    fs::write(root.join("unrelated"), "private")?;
    // Construct a real Git symlink entry without needing host symlink privileges.
    git(root, &["add", "."])?;
    fs::write(root.join("link-target"), "/etc")?;
    let link = git(root, &["hash-object", "-w", "link-target"])?;
    git(
        root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            "120000",
            &link,
            "symlink",
        ],
    )?;
    git(root, &["commit", "-qm", "fixture"])?;
    let revision = git(root, &["rev-parse", "HEAD"])?;
    fs::write(root.join("src/main.rs"), "uncommitted host data")?;
    let mut spec = ProjectSpec::observe("Fixture", "Ship");
    spec.repos.push(Repository {
        name: "work".into(),
        branch: "main".into(),
        remote: "team/project".into(),
        revision,
        inputs: vec!["src".into()],
        excluded: vec![],
        writable: vec!["src".into()],
        generated: vec!["src/managed".into()],
    });
    let roots = Map::from([("work".into(), root.to_path_buf())]);
    let tree = Tree::open(&spec, &roots, 4096).await?;
    assert_eq!(tree.files.len(), 2);
    let data = tree.reader().read("work/src/main.rs").await?;
    assert_eq!(data, b"fn train() {}\n");
    let context = tree.context("rail train", 500).await?;
    assert_eq!(context.files[0].path, "work/src/main.rs");
    assert!(context.used <= 500);
    let proposal = |path: &str| Proposal {
        summary: "adjust behavior".into(),
        edits: vec![Edit {
            repo: "work".into(),
            path: path.into(),
            content: "fn train() { go() }\n".into(),
            remove: false,
        }],
    };
    for path in private.into_iter().chain([
        "../x",
        "src/.git/config",
        "unrelated",
        "src/managed/one",
        "src/AGENTS.md",
        "src/.github/workflows/build.yml",
        "src/main.rs/child",
    ]) {
        assert!(
            ChangeSet::create(&tree, "t", proposal(path)).is_err(),
            "{path}"
        );
    }
    let mut change = ChangeSet::create(&tree, "t", proposal("src/main.rs"))?;
    change.changes[0].executable = true;
    assert!(change.compare(&tree).is_err());
    let mut chunks = Map::new();
    let archive = tree
        .archive(|bytes| {
            let key = blake3::hash(bytes).to_hex().to_string();
            chunks.insert(key.clone(), bytes.to_vec());
            Ok(key)
        })
        .await?;
    let restored = Tree::restore(
        &spec,
        archive,
        Arc::new(move |hash| Ok(chunks[hash].clone())),
        4096,
    )?;
    assert_eq!(restored.files, tree.files);
    assert_eq!(restored.reader().read("work/src/main.rs").await?, data);
    assert!(Tree::open(&spec, &roots, 1).await.is_err());
    spec.repos[0].inputs.push("symlink".into());
    assert!(Tree::open(&spec, &roots, 4096).await.is_err());
    Ok(())
}
#[tokio::test]
#[ignore = "requires locally authorized game checkouts, reads pinned Git trees only"]
async fn pilot_inventory() -> Result<()> {
    let spec: ProjectSpec = kithrail_project::Preset::GamePilot.reviewed_pilot()?;
    let dir = std::path::PathBuf::from(std::env::var("KITHRAIL_PILOT")?);
    let roots = spec
        .repos
        .iter()
        .map(|r| (r.name.clone(), dir.join(&r.name)))
        .collect::<Roots>();
    let tree = Tree::open(&spec, &roots, 24 * 1024 * 1024 * 1024).await?;
    println!(
        "Pilot: {} selected files, {} bytes",
        tree.files.len(),
        tree.total
    );
    assert!(!tree.spec.publish);
    let game = &spec.repos[1];
    assert!(!editable(&spec, game, "assets/shared/x.png"));
    assert!(!editable(&spec, game, "rust/shared/src/lib.rs"));
    assert!(editable(&spec, game, "rust/game/src/example.rs"));
    assert!(
        tree.reader()
            .read("game.godot/AGENTS.md")
            .await?
            .starts_with(b"#")
    );
    let start = std::time::Instant::now();
    let index = SymbolIndex::build(&tree).await?;
    println!(
        "Pilot definitions {:?} in {:?}",
        index.coverage,
        start.elapsed()
    );
    let found = index.search("settlement", 32);
    assert!(!found.is_empty());
    let section = tree.context_with("settlement", 12000, &found).await?;
    assert!(section.files.iter().any(|f| {
        found
            .iter()
            .any(|s| s.path == f.path && f.body.contains(&s.name))
    }));
    assert!(section.used <= 12000);
    Ok(())
}

#[tokio::test]
async fn proposal_patch_checks_against_pinned_index_without_touching_worktree() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let root = folder.path();
    git(root, &["init", "-q", "-b", "main"])?;
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/train.sh"), "echo first\n")?;
    fs::write(root.join("src/retire"), "old")?;
    git(root, &["add", "src"])?;
    git(root, &["update-index", "--chmod=+x", "src/train.sh"])?;
    git(root, &["commit", "-qm", "example"])?;
    let revision = git(root, &["rev-parse", "HEAD"])?;
    let mut spec = ProjectSpec::observe("Branch", "A test");
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "owner/demo".into(),
        revision,
        branch: "main".into(),
        inputs: vec!["src".into()],
        writable: vec!["src".into()],
        excluded: vec![],
        generated: vec![],
    });
    let tree = Tree::open(&spec, &[("demo".into(), root.to_owned())].into(), 65536).await?;
    fs::write(root.join("src/train.sh"), "private unfinished edit")?;
    let edits = [
        ("src/train.sh", "echo second\n", false),
        ("src/retire", "", true),
        (
            "src/origins ✨.txt",
            "second\n+++ after\n--- before\nno final newline",
            false,
        ),
    ]
    .map(|(p, s, remove)| Edit {
        repo: "demo".into(),
        path: p.into(),
        content: s.into(),
        remove,
    });
    let cs = ChangeSet::create(
        &tree,
        "train",
        Proposal {
            summary: "Change the train departure".into(),
            edits: edits.into(),
        },
    )?;
    let patch = cs.patch(&tree, "demo").await?;
    assert!(patch.contains("-echo first\n+echo second"));
    assert!(!patch.contains("private unfinished"));
    assert!(patch.contains("100755"));
    assert!(cs.patch(&tree, "other").await.is_err());
    let dest = folder.path().join("review.patch");
    fs::write(&dest, &patch)?;
    git(
        root,
        &["apply", "--check", "--cached", dest.to_str().unwrap()],
    )?;
    assert_eq!(
        fs::read_to_string(root.join("src/train.sh"))?,
        "private unfinished edit"
    );
    assert_eq!(git(root, &["show", ":src/train.sh"])?, "echo first");
    Ok(())
}

#[tokio::test]
async fn external_commits_require_the_exact_complete_reviewed_delta() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    git(root, &["init", "-qb", "main"])?;
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/old"), "remove")?;
    fs::write(root.join("src/stops"), "before")?;
    git(root, &["add", "src"])?;
    git(root, &["commit", "-qm", "pinned"])?;
    let base = git(root, &["rev-parse", "HEAD"])?;
    let mut spec = ProjectSpec::observe("Station", "One exact approved change");
    spec.repos.push(Repository {
        name: "work".into(),
        branch: "main".into(),
        remote: "local/work".into(),
        revision: base.clone(),
        inputs: vec!["src".into()],
        excluded: vec![],
        writable: vec!["src".into()],
        generated: vec![],
    });
    spec.checks.push(Check {
        repo: "work".into(),
        name: "test".into(),
        argv: vec!["test".into(), "-f".into(), "src/stops".into()],
        visual: false,
        capture_after_stdout: None,
        expected_stdout: None,
    });
    let roots = [("work".into(), root.to_owned())].into();
    let tree = Tree::open(&spec, &roots, 1024).await?;
    let edits = [
        ("old", "", true),
        ("stops", "after", false),
        ("new space", "new", false),
    ]
    .into_iter()
    .map(|(path, value, remove)| Edit {
        repo: "work".into(),
        path: format!("src/{path}"),
        content: value.into(),
        remove,
    })
    .collect();
    let cs = ChangeSet::create(
        &tree,
        "test",
        Proposal {
            summary: "Update route and retire an unused stop".into(),
            edits,
        },
    )?;
    assert!(cs.external_commits(&tree, &roots).await.is_err());
    fs::remove_file(root.join("src/old"))?;
    fs::write(root.join("src/stops"), "after")?;
    fs::write(root.join("src/new space"), "new")?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-qm", "external"])?;
    let entries = cs.external_commits(&tree, &roots).await?;
    assert_eq!(entries[0].commit, git(root, &["rev-parse", "HEAD"])?);
    assert_eq!(entries[0].tree, git(root, &["rev-parse", "HEAD^{tree}"])?);
    git(root, &["update-index", "--chmod=+x", "src/stops"])?;
    git(root, &["commit", "-qm", "extra mode change"])?;
    assert!(cs.external_commits(&tree, &roots).await.is_err());
    git(root, &["update-index", "--chmod=-x", "src/stops"])?;
    fs::write(root.join("unrelated"), "other data")?;
    git(root, &["add", "unrelated"])?;
    git(root, &["commit", "-qm", "extra file"])?;
    assert!(cs.external_commits(&tree, &roots).await.is_err());
    assert_eq!(fs::read_to_string(root.join("unrelated"))?, "other data");
    Ok(())
}

#[tokio::test]
async fn draft_pages_and_complete_review_hunks() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    git(dir, &["init", "-q", "-b", "main"])?;
    fs::create_dir(dir.join("src"))?;
    let body = format!(
        "{}echo 🔑\r\necho previous\r\n",
        "# railway\r\n".repeat(50_000)
    );
    fs::write(dir.join("src/line.sh"), &body)?;
    fs::write(dir.join("src/remove.txt"), "obsolete instructions\n")?;
    fs::write(dir.join("src/sound.wav"), b"\xff\0")?;
    fs::write(dir.join("src/.env"), "railway")?;
    git(dir, &["add", "src"])?;
    git(dir, &["commit", "-qm", "fixture"])?;
    let mut spec = ProjectSpec::observe("Edits", "A railway");
    spec.repos.push(Repository {
        name: "demo".into(),
        branch: "main".into(),
        remote: "demo/project".into(),
        revision: git(dir, &["rev-parse", "HEAD"])?,
        inputs: vec!["src".into()],
        excluded: vec![],
        writable: vec!["src".into()],
        generated: vec![],
    });
    let tree = Tree::open(
        &spec,
        &Map::from([("demo".into(), dir.to_path_buf())]),
        1 << 20,
    )
    .await?;
    let mut draft = DraftEdits::new(&tree, "test", 1);
    let path = "demo/src/line.sh";
    let hits = draft
        .search(&tree, "", r#"{"query":"previous"}"#, 1024)
        .await?;
    assert_eq!(hits["matches"][0]["line"], 50_002);
    assert_eq!(hits["matches"][0]["path"], path);
    let hits = draft
        .search(&tree, "demo/", r#"{"query":"railway"}"#, 1024)
        .await?;
    let n = hits["matches"].as_array().unwrap().len();
    assert!(n > 1 && n < 24);
    assert_eq!(hits["continue_after"], path);
    let args = serde_json::json!({"query":"railway","after":path,"offset":hits["continue_offset"]});
    let next = draft
        .search(&tree, "demo/", &args.to_string(), 1024)
        .await?;
    assert_eq!(next["matches"][0]["line"], n + 1);
    assert_eq!(next["matches"][0]["offset"], hits["continue_offset"]);
    assert!(
        draft
            .search(&tree, "other/", &args.to_string(), 1024)
            .await
            .is_err()
    );
    let page = draft.read(&tree, path, r#"{"line":50001}"#, 9).await?;
    assert_eq!(page["text"], "echo 🔑");
    let next = draft
        .read(
            &tree,
            path,
            &format!(r#"{{"offset":{}}}"#, page["next_offset"]),
            1024,
        )
        .await?;
    assert_eq!(next["text"], "\r\necho previous\r\n");
    assert!(
        draft
            .replace(&tree, path, r#"{"find":"railway","replace":"station"}"#)
            .await
            .is_err()
    );
    assert!(
        draft
            .replace(
                &tree,
                "demo/src/.env",
                r#"{"find":"railway","replace":"station"}"#
            )
            .await
            .is_err()
    );
    draft
        .replace(
            &tree,
            path,
            r#"{"find":"echo previous\n","replace":"echo downtown\necho done\n"}"#,
        )
        .await?;
    let checkpoint = serde_json::to_vec(&draft)?;
    assert!(serde_json::from_slice::<ChangeSet>(&checkpoint).is_err());
    assert!(
        DraftEdits::restore(&tree, "test", 2, &checkpoint)
            .await
            .is_err()
    );
    let mut draft = DraftEdits::restore(&tree, "test", 1, &checkpoint).await?;
    let remove = |p: &str| Edit {
        repo: "demo".into(),
        path: p.into(),
        content: "".into(),
        remove: true,
    };
    assert!(
        draft
            .stage(
                &tree,
                vec![remove("src/remove.txt"), remove("src/sound.wav")]
            )
            .await
            .is_err()
    );
    assert_eq!(serde_json::to_vec(&draft)?, checkpoint);
    draft.stage(&tree, vec![remove("src/remove.txt")]).await?;
    let mut undo = draft.clone();
    assert!(undo.unstage("outside/private").is_err());
    undo.unstage(path)?;
    assert!(!undo.contains(path) && undo.contains("demo/src/remove.txt"));
    assert_eq!(
        undo.read(&tree, path, r#"{"line":50002}"#, 1024).await?["text"],
        "echo previous\r\n"
    );
    undo.unstage("demo/src/remove.txt")?;
    assert!(
        DraftEdits::restore(&tree, "test", 1, &serde_json::to_vec(&undo)?)
            .await?
            .is_empty()
    );
    let change = draft.candidate(&tree, "Replace route with downtown".into())?;
    let new = String::from_utf8(change.changes[0].bytes()?.unwrap())?;
    assert_eq!(new, body.replace("previous", "downtown\r\necho done"));
    let parts = change.review_parts(&tree, 384, 5).await?;
    assert!(parts.len() >= 2 && parts.iter().all(|part| part.len() <= 384));
    let patch = parts.concat();
    assert!(!patch.contains("Replace route with downtown"));
    for s in ["-echo previous", "+echo downtown", "-obsolete instructions"] {
        assert!(patch.contains(s), "{s} missing from {patch}");
    }
    for (bytes, turns) in [(256, 1), (384, 1), (128, 5), (4096, 0)] {
        let err = change.review_parts(&tree, bytes, turns).await.unwrap_err();
        assert!(err.is::<PatchCapacity>(), "{err}");
    }
    // A broken source reference must not hold this reviewer permanently.
    let mut invalid = change.clone();
    invalid.changes[0].before = Some("0".repeat(64));
    let err = invalid.review_parts(&tree, 384, 5).await.unwrap_err();
    assert!(!err.is::<PatchCapacity>(), "{err}");
    assert_eq!(fs::read_to_string(dir.join("src/line.sh"))?, body);
    Ok(())
}

#[tokio::test]
async fn index_finds_code_beyond_the_scan_window_and_pins_the_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"])?;
    fs::create_dir(root.join("src"))?;
    fs::create_dir(root.join("src/private"))?;
    for i in 0..202 {
        fs::write(
            root.join(format!("src/alpha{i}.rs")),
            format!("fn filler_{i}() {{}}\n"),
        )?;
    }
    fs::write(
        root.join("src/private/api.py"),
        "def boarding_disallowed():\n    return False\n",
    )?;
    fs::write(
        root.join("src/zulu.rs"),
        format!(
            "{}\npub fn computeBoardingPrice(id: usize) -> u32 {{ 0 }}\n",
            "// overview\n".repeat(800)
        ),
    )?;
    git(root, &["add", "src"])?;
    git(root, &["commit", "-qm", "Base"])?;
    let mut spec = ProjectSpec::observe("Browse", "Find relevant code.");
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "local/demo".into(),
        branch: "main".into(),
        revision: git(root, &["rev-parse", "HEAD"])?,
        inputs: vec!["src".into()],
        excluded: vec!["src/private".into()],
        writable: vec!["src".into()],
        generated: vec![],
    });
    let roots = Map::from([("demo".into(), root.to_owned())]);
    let first = Tree::open(&spec, &roots, 1048576).await?;
    fs::write(root.join("src/zulu.rs"), "fn replacement() {}\n")?;
    let query = "Improve boarding price rounding";
    let index = SymbolIndex::build(&first).await?;
    assert_eq!(index.coverage.scanned, 203);
    assert_eq!(index.coverage.definitions, 203);
    assert!(index.search("disallowed", 10).is_empty());
    let hits = index.search(query, 20);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line, 802);
    let context = first.context_with(query, 512, &hits).await?;
    assert_eq!(context.files[0].path, "demo/src/zulu.rs");
    assert!(context.files[0].body.contains("computeBoardingPrice"));
    assert!(context.used <= 512);
    git(root, &["add", "src/zulu.rs"])?;
    git(root, &["commit", "-qm", "Rename"])?;
    spec.repos[0].revision = git(root, &["rev-parse", "HEAD"])?;
    let second = Tree::open(&spec, &roots, 1048576).await?;
    assert_ne!(SymbolIndex::key(&first), SymbolIndex::key(&second));
    assert!(
        second
            .context_with(query, 512, &hits)
            .await?
            .files
            .iter()
            .all(|f| !f.body.contains("computeBoardingPrice"))
    );
    let index = SymbolIndex::build(&second).await?;
    assert!(index.search(query, 20).is_empty());
    assert_eq!(index.search("replacement", 1)[0].line, 1);
    Ok(())
}

#[tokio::test]
async fn guided_access_lists_only_pinned_authorized_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"])?;
    for folder in ["src/checks", "src/internal", "src/internality"] {
        fs::create_dir_all(root.join(folder))?;
    }
    for path in [
        "checks/run.py",
        "internal/notes",
        "internality/data",
        "AGENTS.md",
        ".env",
    ] {
        fs::write(root.join("src").join(path), "pin")?;
    }
    for i in 0..67 {
        fs::write(root.join(format!("src/item{i:02}")), "a")?;
    }
    git(root, &["add", "src"])?;
    git(root, &["commit", "-qm", "Example tree"])?;
    fs::write(root.join("src/item42"), "unsaved changes")?;
    fs::write(root.join("src/untracked"), "private")?;
    let mut spec = ProjectSpec::observe("Guided", "Read only the selected files");
    spec.repos.push(Repository {
        name: "demo".into(),
        branch: "main".into(),
        remote: "local/demo".into(),
        revision: git(root, &["rev-parse", "HEAD"])?,
        inputs: vec!["src".into()],
        excluded: vec!["src/internal".into()],
        writable: vec!["src".into()],
        generated: vec![],
    });
    spec.protected_paths.push("src/checks".into());
    let roots = Map::from([("demo".into(), root.to_path_buf())]);
    let tree = Tree::open(&spec, &roots, 4096).await?;
    tree.check_import_paths().await?;
    let all = tree.access_page(&AccessFilter::default())?;
    assert_eq!(
        (all.files, all.bytes, all.writable, all.writable_bytes),
        (70, 76, 68, 70)
    );
    assert_eq!(all.entries.len(), 32);
    assert_eq!(all.expected, tree.fingerprint());
    let wire = serde_json::to_string(&all)?;
    for text in [
        "internal/notes",
        ".env",
        "untracked",
        "unsaved changes",
        root.to_str().unwrap(),
    ] {
        assert!(!wire.contains(text));
    }
    assert!(
        all.entries
            .iter()
            .any(|e| e.path == "src/checks/run.py" && !e.writable)
    );
    assert!(
        all.entries
            .iter()
            .any(|e| e.path == "src/internality/data" && e.writable)
    );
    assert!(
        all.entries
            .iter()
            .any(|e| e.path == "src/AGENTS.md" && !e.writable)
    );
    let filtered = tree.access_page(&AccessFilter {
        offset: 32,
        query: "ITEM".into(),
        writable_only: true,
    })?;
    assert_eq!(filtered.expected, all.expected);
    assert_eq!(filtered.matches, 67);
    assert_eq!(filtered.entries[10].path, "src/item42");
    assert_eq!(filtered.entries[10].bytes, 1);
    assert!(
        tree.access_page(&AccessFilter {
            offset: usize::MAX,
            ..Default::default()
        })
        .is_err()
    );
    for (excluded, protected) in [
        ("src/interna", "src/checks"),
        ("src/internal", "src/check"),
        ("src/*", "src/checks"),
        ("src/internal", "src/internal/notes"),
    ] {
        let mut changed = spec.clone();
        changed.repos[0].excluded = vec![excluded.into()];
        changed.protected_paths = vec![protected.into()];
        let other = Tree::open(&changed, &roots, 4096).await?;
        assert_ne!(other.fingerprint(), all.expected);
        assert!(other.check_import_paths().await.is_err());
    }
    spec.protected_paths = vec!["../tmp".into()];
    assert!(spec.check().is_err());
    Ok(())
}

#[tokio::test]
async fn workspace_roots_bound_the_registry_and_invalidate_old_layers() -> Result<()> {
    let mut spec: ProjectSpec =
        serde_json::from_str(include_str!("../../../examples/kithrail-scheduler.json"))?;
    spec.check()?;
    let locks = spec.dependencies.clone();
    let path = "kithrail/Cargo.lock";
    assert_eq!(locks, [path]);
    assert!(!spec.publish);
    let repo = &spec.repos[0];
    assert!(editable(&spec, repo, "crates/scheduler/tests/limits.rs"));
    for file in [
        "Cargo.toml",
        "Cargo.lock",
        "crates/scheduler/src/lib.rs",
        "crates/core/src/lib.rs",
    ] {
        assert!(!editable(&spec, repo, file));
    }

    let folder = tempfile::tempdir()?;
    let root = folder.path();
    let shared = r#"
version = 4
[[package]]
name = "kithrail-scheduler"
version = "0.1.0"
dependencies = ["kithrail-core", "rand 0.8.0"]
[[package]]
name = "kithrail-core"
version = "0.1.0"
dependencies = ["serde"]
[[package]]
name = "desktop"
version = "0.1.0"
dependencies = ["rand 0.9.0"]
"#;
    let mut lock = shared.to_owned();
    for (name, version, dependencies) in [
        ("serde", "1.0.0", "[]"),
        ("rand", "0.8.0", "['serde']"),
        ("rand", "0.9.0", "[]"),
    ] {
        lock.push_str(&format!(
            r#"
[[package]]
name = "{name}"
version = "{version}"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "{}"
dependencies = {dependencies}
"#,
            "b".repeat(64)
        ));
    }
    git(root, &["init", "-qb", "main"])?;
    fs::write(root.join("Cargo.lock"), &lock)?;
    git(root, &["add", "Cargo.lock"])?;
    git(root, &["commit", "-qm", "workspace"])?;
    spec.repos[0].revision = git(root, &["rev-parse", "HEAD"])?;
    let roots = Roots::from([("kithrail".into(), root.to_owned())]);
    let mut tree = Tree::open(&spec, &roots, 1 << 20).await?;
    fs::write(root.join("Cargo.lock"), "ignore uncommitted changes")?;
    let scoped = tree.cargo_plan(&locks).await?;
    assert_eq!(scoped.roots, spec.cargo_roots);
    assert_eq!(
        scoped
            .packages
            .iter()
            .map(|p| p.filename())
            .collect::<Result<Vec<_>>>()?,
        ["rand-0.8.0.crate", "serde-1.0.0.crate"]
    );
    assert!(scoped.applicable(&tree));
    tree.spec
        .cargo_roots
        .insert("kithrail/more/Cargo.lock".into(), vec!["other".into()]);
    assert!(!scoped.applicable(&tree));
    assert!(tree.cargo_plan(&locks).await.is_err());

    tree.spec.cargo_roots.clear();
    assert!(!scoped.applicable(&tree));
    let original = tree.cargo_plan(&locks).await?;
    assert_eq!(original.packages.len(), 3);
    let json = serde_json::to_value(&original)?;
    assert!(json.get("roots").is_none());
    assert!(serde_json::from_value::<CargoPlan>(json)?.applicable(&tree));
    tree.spec
        .cargo_roots
        .insert(path.into(), vec!["kithrail-core".into()]);
    assert!(!original.applicable(&tree) && !scoped.applicable(&tree));
    assert_eq!(tree.cargo_plan(&locks).await?.packages.len(), 1);

    for name in ["nonexistent", "serde"] {
        tree.spec.cargo_roots.insert(path.into(), vec![name.into()]);
        assert!(tree.cargo_plan(&locks).await.is_err());
    }
    for bad in [
        vec![],
        vec!["../other".into()],
        vec!["crate".into(), "crate".into()],
    ] {
        tree.spec.cargo_roots.insert(path.into(), bad);
        assert!(tree.spec.check().is_err());
    }
    for bad in [
        "elsewhere/Cargo.lock",
        "kithrail/../Cargo.lock",
        "kithrail/nested/Cargo.lock",
        "kithrail/Cargo.toml",
    ] {
        tree.spec.cargo_roots = Map::from([(bad.into(), vec!["kithrail-core".into()])]);
        assert!(tree.spec.check().is_err());
    }
    Ok(())
}

#[tokio::test]
async fn connection_freezes_committed_inputs_and_excludes_checkout_paths() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"])?;
    git(
        root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/private-organization/private-repo.git",
        ],
    )?;
    let base = Preset::KithrailChecks.spec()?;
    for path in &base.repos[0].inputs {
        let dest = root.join(path);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::write(dest, "// protected file\n")?;
    }
    fs::write(root.join("private-other"), "outside this scope")?;
    git(root, &["add", "."])?;
    git(root, &["commit", "-qm", "fixture"])?;
    let pin = git(root, &["rev-parse", "HEAD"])?;
    let request = CheckoutRequest {
        preset: Preset::KithrailChecks,
        roots: Map::from([("kithrail".into(), root.into())]),
        name: Some("Diagnostics".into()),
        allowed_model_licenses: Some(ModelLicenses([ModelLicense::Mit].into())),
        hosted_providers: Default::default(),
    };
    let before = request.clone().preview().await?;
    assert_eq!(before.files, 3);
    assert_eq!(before.spec.allowed_providers, ["local".to_owned()].into());
    let mut change = request.clone();
    change.hosted_providers = ["codex", "claude", "cursor"].map(str::to_owned).into();
    let external = change.clone().preview().await?;
    assert!(external.confirm(&before.expected).is_err());
    assert_eq!(
        external.spec.allowed_providers,
        ["local", "codex", "claude", "cursor"]
            .map(str::to_owned)
            .into()
    );
    assert!(!external.spec.publish);
    change.hosted_providers.insert("unreviewed".to_owned());
    assert!(change.preview().await.is_err());
    assert_eq!(before.spec.repos[0].revision, pin);
    assert_eq!(before.inputs[0].writable, 0);
    assert_eq!(
        before.spec.allowed_model_licenses,
        request.allowed_model_licenses
    );
    let serialized = serde_json::to_string(&before)?;
    assert!(
        !serialized.contains("private-organization")
            && !serialized.contains(root.to_str().unwrap())
    );
    let file = root.join(&base.repos[0].inputs[0]);
    fs::write(&file, "// still editing\n")?;
    request.clone().preview().await?.confirm(&before.expected)?;
    assert_eq!(fs::read_to_string(&file)?, "// still editing\n");
    let mut changed = request.clone();
    changed.allowed_model_licenses = None;
    assert!(changed.preview().await?.confirm(&before.expected).is_err());
    let mut extra = request.clone();
    extra.roots.insert("other".into(), root.into());
    assert!(extra.preview().await.is_err());
    git(
        root,
        &[
            "commit",
            "--allow-empty",
            "-qm",
            "new commit, identical tree",
        ],
    )?;
    assert!(
        request
            .clone()
            .preview()
            .await?
            .confirm(&before.expected)
            .is_err()
    );
    git(root, &["checkout", "--detach", "-q"])?;
    assert!(request.preview().await.is_err());
    Ok(())
}

#[test]
fn connected_scopes_are_local_and_bound_to_reviewable_changes() -> Result<()> {
    for preset in [
        Preset::GamePilot,
        Preset::GameExports,
        Preset::KithrailScheduling,
        Preset::KithrailDevelopment,
        Preset::KithrailRuntime,
        Preset::KithrailChecks,
    ] {
        let spec = preset.spec()?;
        assert!(!spec.publish);
        assert_eq!(spec.allowed_providers, ["local".into()].into());
        assert!(!spec.checks.is_empty());
    }
    let dev = Preset::KithrailDevelopment.spec()?;
    let source = &dev.repos[0];
    for path in [
        "crates/project/src/context.rs",
        "crates/project/src/symbols.rs",
        "crates/scheduler/tests/allocation.rs",
        "crates/avatar/src/lib.rs",
        "crates/project/tests/search.rs",
    ] {
        assert!(editable(&dev, source, path), "{path}");
    }
    for path in [
        "crates/core/src/domain.rs",
        "crates/project/src/self_project/check.py",
        "crates/project/src/access.rs",
        "crates/project/tests/snapshot.rs",
        "crates/project/Cargo.toml",
        "crates/providers/src/threads.rs",
        "crates/publisher/src/github.rs",
        "crates/scheduler/src/tests/history.rs",
        "Cargo.lock",
        "examples/kithrail.json",
    ] {
        assert!(!editable(&dev, source, path), "{path}");
    }
    let engine = Preset::KithrailRuntime.spec()?;
    let scoped = &engine.repos[0];
    for spec in [&dev, &engine] {
        let repository = &spec.repos[0];
        let contract = "crates/project/src/self_project/priority_contract.rs";
        assert!(!editable(spec, repository, contract));
        assert_eq!(
            spec.checks[0].argv[4],
            include_str!("../src/self_project/priority_contract.rs")
        );
        assert!(repository.inputs.iter().any(|p| p == "crates/windows"));
        assert!(
            spec.protected_paths
                .iter()
                .any(|p| p == "kithrail/crates/windows")
        );
        for path in ["crates/windows/Cargo.toml", "crates/windows/src/lib.rs"] {
            assert!(!editable(spec, repository, path));
        }
    }
    assert_eq!(engine.min_disk_mib, 6144);
    assert!(
        scoped
            .inputs
            .iter()
            .any(|p| p == "scripts/guest-loopback-test.py")
    );
    assert!(!editable(&engine, scoped, "scripts/guest-loopback-test.py"));
    for path in [
        "crates/runtime/src/workflow.rs",
        "crates/runtime/src/prompts/outline.rs",
        "crates/runtime/src/focus.rs",
        "crates/runtime/src/coordination.rs",
        "crates/runtime/tests/priority.rs",
    ] {
        assert!(editable(&engine, scoped, path), "{path}");
        assert!(!editable(&dev, source, path), "{path}");
    }
    for path in [
        "crates/runtime/src/control.rs",
        "crates/runtime/src/lib.rs",
        "crates/runtime/src/providers.rs",
        "crates/providers/src/ledger.rs",
        "crates/runtime/src/tests/publication.rs",
        "crates/core/src/domain.rs",
        "crates/runtime/src/publishing.rs",
        "crates/project/src/self_project/check.py",
        "crates/publisher/src/github.rs",
        "crates/isolation/src/lib.rs",
        "Cargo.lock",
    ] {
        assert!(!editable(&engine, scoped, path), "{path}");
    }
    assert_eq!(
        engine.cargo_roots["kithrail/Cargo.lock"],
        ["kithrail-runtime"]
    );
    assert_eq!(engine.toolchains["openssl-static"], "3.5");
    assert_eq!(engine.checks[0].argv.last().unwrap(), "runtime");
    let app = Preset::KithrailScheduling.spec()?;
    let repo = &app.repos[0];
    for path in [
        "crates/scheduler/src/priority.rs",
        "crates/scheduler/src/focus.rs",
        "crates/scheduler/tests/fairness.rs",
    ] {
        assert!(editable(&app, repo, path));
    }
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "crates/core/src/domain.rs",
        "crates/scheduler/src/lib.rs",
        "crates/scheduler/src/tests/history.rs",
        "crates/scheduler/Cargo.toml",
        "crates/runtime/src/workflow.rs",
    ] {
        assert!(!editable(&app, repo, path));
    }
    assert!(
        Preset::GameExports
            .spec()?
            .repos
            .iter()
            .all(|r| r.writable.is_empty())
    );
    Ok(())
}

#[tokio::test]
async fn pinned_edits_survive_only_unchanged_file_contents_and_modes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    git(root, &["init", "-q", "-b", "main"])?;
    fs::create_dir(root.join("src"))?;
    for file in ["same", "changed", "removed", "mode"] {
        fs::write(root.join("src").join(file), "before")?;
    }
    git(root, &["add", "src"])?;
    git(root, &["commit", "-qm", "base"])?;
    let mut spec = ProjectSpec::observe("Sources", "Check progress across revisions.");
    spec.repos.push(Repository {
        name: "demo".into(),
        remote: "fixture/demo".into(),
        branch: "main".into(),
        revision: git(root, &["rev-parse", "HEAD"])?,
        inputs: vec!["src".into()],
        writable: vec!["src".into()],
        excluded: vec![],
        generated: vec![],
    });
    let roots = Map::from([("demo".into(), root.to_path_buf())]);
    let tree = Tree::open(&spec, &roots, 1 << 20).await?;
    let mut edits = vec![];
    for file in ["same", "changed", "removed", "mode", "added", "new"] {
        let remove = file == "removed";
        edits.push(Edit {
            repo: "demo".into(),
            path: format!("src/{file}"),
            remove,
            content: if remove {
                String::new()
            } else {
                "proposed".into()
            },
        });
    }
    let mut draft = DraftEdits::pinned(&tree, "task", 0);
    draft.stage(&tree, edits.clone()).await?;
    let bytes = serde_json::to_vec(&draft)?;
    let mut correction = draft.clone();
    let mut first = edits[0].clone();
    assert!(!correction.stage_replacement(&tree, first.clone()).await?);
    first.content = "before".into();
    assert!(correction.stage_replacement(&tree, first.clone()).await?);
    assert!(!correction.stage_replacement(&tree, first).await?);
    assert!(
        correction
            .stage_replacement(&tree, edits[2].clone())
            .await
            .is_err()
    );
    let resumed = DraftEdits::restore(&tree, "task", 0, &serde_json::to_vec(&correction)?).await?;
    assert!(!resumed.contains("demo/src/same"));
    assert_eq!(resumed.staged_text("demo/src/changed"), Some("proposed"));
    assert!(resumed.contains("demo/src/removed"));
    assert_eq!(
        resumed
            .candidate(&tree, "Keep the other corrections.".into())?
            .changes
            .len(),
        edits.len() - 1
    );
    edits.reverse();
    let mut second = DraftEdits::pinned(&tree, "task", 0);
    second.stage(&tree, edits).await?;
    assert_eq!(bytes, serde_json::to_vec(&second)?);
    let mut bad: serde_json::Value = serde_json::from_slice(&bytes)?;
    bad["originals"]["demo/src/same"] = serde_json::Value::Null;
    assert!(
        DraftEdits::restore(&tree, "task", 0, &serde_json::to_vec(&bad)?)
            .await
            .is_err()
    );
    let old = DraftEdits::restore(&tree, "task", 0, &bytes).await?;
    let change = old.candidate(
        &tree,
        "Update the schedule and remove an unused source.".into(),
    )?;
    fs::write(root.join("src/changed"), "a new value")?;
    fs::write(root.join("src/added"), "someone else's new file")?;
    fs::write(root.join("src/removed"), "another editor saved this")?;
    git(root, &["add", "src"])?;
    git(root, &["update-index", "--chmod=+x", "src/mode"])?;
    git(root, &["commit", "-qm", "parallel changes"])?;
    let mut next = spec.clone();
    next.repos[0].revision = git(root, &["rev-parse", "HEAD"])?;
    let next_tree = Tree::open(&next, &roots, 1 << 20).await?;
    assert!(
        DraftEdits::restore(&next_tree, "task", 0, &bytes)
            .await
            .is_err()
    );
    assert!(
        old.clone()
            .advance(&next_tree, &spec, "task", 1)
            .await
            .is_err()
    );
    assert!(
        old.clone()
            .advance(&next_tree, &spec, "other", 0)
            .await
            .is_err()
    );
    let mut policy = spec.clone();
    policy.vision = "New instructions".into();
    assert!(
        old.clone()
            .advance(&next_tree, &policy, "task", 0)
            .await
            .is_err()
    );
    for candidate in [old, DraftEdits::from_source(&change, &spec, "task", 0)?] {
        let (mut carried, conflicts) = candidate.advance(&next_tree, &spec, "task", 0).await?;
        assert_eq!(
            conflicts,
            [
                "demo/src/added",
                "demo/src/changed",
                "demo/src/mode",
                "demo/src/removed"
            ]
        );
        assert_eq!(carried.staged_text("demo/src/same"), Some("proposed"));
        assert_eq!(carried.staged_text("demo/src/new"), Some("proposed"));
        assert_eq!(carried.state().as_array().unwrap().len(), 2);
        assert!(carried.single_text("demo/src/new").is_none());
        carried.unstage("demo/src/new")?;
        assert!(carried.single_text("demo/src/new").is_none());
        assert_eq!(carried.single_text("demo/src/same"), Some("proposed"));
        DraftEdits::restore(&next_tree, "task", 0, &serde_json::to_vec(&carried)?).await?;
    }
    Ok(())
}
