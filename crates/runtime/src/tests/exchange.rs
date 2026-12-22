//! A private, one-shot file exchange between two opt-in test processes.
//! Only temporary test identities and their observations cross this boundary.
use super::*;
use std::fs;

pub(super) fn directory() -> Result<PathBuf> {
    let exchange = PathBuf::from(
        std::env::var_os("KITHRAIL_TEST_OBSERVATIONS").context("run the Network handoff test")?,
    );
    let meta = exchange.symlink_metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            meta.permissions().mode() & 0o077 == 0,
            "expected a private exchange directory"
        );
    }
    #[cfg(windows)]
    kithrail_windows::check_private(&exchange, true)?;
    ensure!(
        meta.is_dir() && exchange.read_dir()?.next().is_none(),
        "expected an empty, private exchange directory"
    );
    Ok(exchange)
}

pub(super) fn write(dir: &Path, file: &str, data: &Value) -> Result<()> {
    use std::io::Write;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&serde_json::to_vec(data)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(dir.join(file))?;
    Ok(())
}

pub(super) async fn signal(dir: &Path, file: &str) -> Result<String> {
    let path = dir.join(file);
    tokio::time::timeout(Duration::from_secs(120), async {
        while !path.try_exists()? {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let meta = path.symlink_metadata()?;
        ensure!(meta.is_file() && meta.len() <= 64, "invalid test message");
        Ok::<_, anyhow::Error>(fs::read_to_string(path)?)
    })
    .await?
}
