use super::*;
use std::process::Command;
use tokio_util::sync::CancellationToken;

// Re-enter only this test in a short-lived worker. No unwinding, cancellation
// or destructor can remove the partial copy on its behalf.
#[tokio::test]
async fn interrupted_copy_reclaims_only_the_abandoned_transfer() -> Result<()> {
    const CHILD: &str = "KITHRAIL_MODEL_INSTALL_EXIT_TEST";
    if let Some(root) = std::env::var_os(CHILD) {
        let root = PathBuf::from(root);
        let mut model = crate::catalog()?.remove(0);
        let source = root.join("incoming");
        model.bytes = source.metadata()?.len();
        let input = model.open_weights(&source).await?;
        let dest = model.target(&root.join("cache"), model.bytes).await?;
        model
            .copy_to_cache(input, &dest, &CancellationToken::new(), |written| {
                if written >= 2 * 1024 * 1024 {
                    std::process::exit(73);
                }
            })
            .await?;
        anyhow::bail!("expected process interruption");
    }
    let root = tempfile::tempdir()?;
    let cache = root.path().join("cache");
    fs::create_dir(&cache)?;
    let source = root.path().join("incoming");
    File::create_new(&source)?.set_len(4 * 1024 * 1024)?;
    let verified = cache.join(format!("{}.gguf", "1".repeat(64)));
    fs::write(&verified, b"GGUFretained")?;
    let legacy = cache.join(".tmpuntracked");
    fs::write(&legacy, b"unrelated")?;
    let trial = cache.join(".trial-reserved");
    fs::create_dir(&trial)?;
    fs::write(trial.join("weights.gguf"), b"trial")?;
    let (active, lease) = Lease::ordinary(&cache)?;
    fs::write(active.path(), b"live")?;
    let status = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "cache_install::tests::interrupted_copy_reclaims_only_the_abandoned_transfer",
        ])
        .env(CHILD, root.path())
        .stdout(std::process::Stdio::null())
        .status()?;
    assert_eq!(status.code(), Some(73));
    assert!(fs::read_dir(&cache)?.flatten().any(|e| {
        e.path()
            .join(PART)
            .metadata()
            .is_ok_and(|m| m.len() >= 1024 * 1024)
    }));
    assert_eq!(recover_model_installs(&cache)?, 1);
    assert_eq!(recover_model_installs(&cache)?, 0);
    assert_eq!(fs::read(active.path())?, b"live");
    assert_eq!(fs::read(verified)?, b"GGUFretained");
    assert_eq!(fs::read(legacy)?, b"unrelated");
    assert_eq!(fs::read(trial.join("weights.gguf"))?, b"trial");
    assert_eq!(source.metadata()?.len(), 4 * 1024 * 1024);
    drop((active, lease));
    assert_eq!(fs::read_dir(&cache)?.count(), 3);
    Ok(())
}

#[test]
fn foreign_entries_and_replaced_weights_are_not_reclaimed() -> Result<()> {
    let cache = tempfile::tempdir()?;
    let root = cache.path();
    let (mut temp, lease) = Lease::ordinary(root)?;
    temp.write_all(b"original")?;
    let part = temp.path().to_owned();
    fs::rename(&part, root.join("kept"))?;
    new_file(&part)?.write_all(b"replacement")?;
    drop((temp, lease));
    let (temp, lease) = Lease::ordinary(root)?;
    let extra = lease.dir.join("unrelated");
    fs::write(&extra, b"not a transfer")?;
    let second_part = temp.path().to_owned();
    drop((temp, lease));
    let (temp, lease) = Lease::ordinary(root)?;
    let damaged = temp.path().to_owned();
    let journal = lease.dir.join(LOCK);
    lease.lock.set_len(3)?;
    drop((temp, lease));
    assert_eq!(recover_model_installs(root)?, 0);
    assert_eq!(fs::read(&part)?, b"replacement");
    assert_eq!(fs::read(root.join("kept"))?, b"original");
    assert_eq!(fs::read(&extra)?, b"not a transfer");
    assert!(second_part.is_file() && damaged.is_file() && journal.is_file());
    fs::remove_file(extra)?;
    assert_eq!(recover_model_installs(root)?, 1);
    assert!(!second_part.exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_data_or_roots_are_left_in_place() -> Result<()> {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir()?;
    let cache = root.path().join("cache");
    fs::create_dir(&cache)?;
    let (file, lease) = Lease::ordinary(&cache)?;
    let part = file.path().to_owned();
    let external = root.path().join("published");
    fs::hard_link(&part, &external)?;
    drop((file, lease));
    assert_eq!(recover_model_installs(&cache)?, 0);
    assert!(part.is_file() && external.is_file());
    fs::remove_file(&part)?;
    symlink(&external, &part)?;
    let link = root.path().join("linked");
    symlink(&cache, &link)?;
    assert!(recover_model_installs(&link).is_err());
    assert_eq!(recover_model_installs(&cache)?, 0);
    assert!(part.is_symlink() && external.is_file());
    Ok(())
}
