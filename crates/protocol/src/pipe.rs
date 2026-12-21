//! Local-only duplex IPC. The name identifies a profile, never authorizes
//! a client. Windows checks the caller's token against the protected DACL.
//! Clients verify the server's owner on the connected handle before writing.
use super::{MAX_IPC, frame};
use anyhow::{Context, Result, ensure};
use std::{io, os::windows::ffi::OsStrExt, path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
    time::timeout,
};

fn name(home: &Path) -> Result<String> {
    let profile = home.canonicalize()?;
    kithrail_windows::check_private(&profile, true)?;
    let mut hash = blake3::Hasher::new();
    for unit in profile.as_os_str().encode_wide() {
        hash.update(&unit.to_le_bytes());
    }
    Ok(format!(r"\\.\pipe\Kithrail-{}", hash.finalize().to_hex()))
}

pub struct Listener {
    path: String,
    next: NamedPipeServer,
}
fn create(path: &str, first: bool) -> io::Result<NamedPipeServer> {
    kithrail_windows::with_private_attributes(false, |attributes| {
        // SAFETY: attributes and the underlying descriptor remain live until
        // the synchronous CreateNamedPipe call completes.
        let server = unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(path, attributes)?
        };
        kithrail_windows::check_owner(&server)?;
        Ok(server)
    })
}
impl Listener {
    pub fn bind(home: &Path) -> Result<Self> {
        let path = name(home)?;
        Ok(Self {
            next: create(&path, true)?,
            path,
        })
    }
    pub async fn accept(&mut self) -> io::Result<(NamedPipeServer, ())> {
        self.next.connect().await?;
        // Keep a live instance from bind through shutdown.
        let next = create(&self.path, false)?;
        Ok((std::mem::replace(&mut self.next, next), ()))
    }
}
pub(super) fn exchange(home: &Path, body: &[u8], wait: u64) -> Result<Vec<u8>> {
    let path = name(home)?;
    let request = frame(body, MAX_IPC)?;
    // rpc is synchronous and can be called from a Tokio worker. Use a
    // dedicated IO driver so nested block_on never stalls that runtime.
    std::thread::Builder::new()
        .name("kithrail-ipc".into())
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(async move {
                    let mut attempt = 0;
                    let mut pipe = loop {
                        // SECURITY_ANONYMOUS. Tokio adds SECURITY_SQOS_PRESENT.
                        match ClientOptions::new().security_qos_flags(0).open(&path) {
                            Ok(p) => break p,
                            Err(e) if e.raw_os_error() == Some(231) && attempt < 40 => {
                                // ERROR_PIPE_BUSY while the server rearms admission.
                                attempt += 1;
                                tokio::time::sleep(Duration::from_millis(25)).await;
                            }
                            Err(e) => return Err(e).context("cannot reach kithraild"),
                        }
                    };
                    kithrail_windows::check_owner(&pipe)?;
                    timeout(Duration::from_secs(15), pipe.write_all(&request)).await??;
                    timeout(Duration::from_secs(wait), async {
                        let n = pipe.read_u32().await? as usize;
                        ensure!(n <= MAX_IPC, "response too large");
                        let mut bytes = vec![0; n];
                        pipe.read_exact(&mut bytes).await?;
                        // Let the server close only after the final byte was read.
                        let _ = pipe.write_u8(1).await;
                        Ok(bytes)
                    })
                    .await?
                })
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("IPC thread stopped"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn local_pipe_reconnects_and_rejects_a_second_server() -> Result<()> {
        let base = tempfile::tempdir()?;
        let root = base.path().join("profile");
        kithrail_windows::create_dir(&root)?;
        let mut server = Listener::bind(&root)?;
        assert!(Listener::bind(&root).is_err());
        for _ in 0..2 {
            let home = root.clone();
            let client = tokio::task::spawn_blocking(move || exchange(&home, b"request", 5));
            let (mut pipe, _) = timeout(Duration::from_secs(5), server.accept()).await??;
            assert_eq!(pipe.read_u32().await?, 7);
            let mut body = [0; 7];
            pipe.read_exact(&mut body).await?;
            assert_eq!(&body, b"request");
            let reply = vec![1; 128 * 1024];
            pipe.write_all(&frame(&reply, MAX_IPC)?).await?;
            assert_eq!(pipe.read_u8().await?, 1);
            assert_eq!(client.await??, reply);
        }
        Ok(())
    }
}
