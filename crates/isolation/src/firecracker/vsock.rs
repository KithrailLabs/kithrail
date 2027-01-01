//! Only the fixed Firecracker CONNECT request can be retried. The caller
//! receives one acknowledged, blocking socket before reading any guest frame.
use anyhow::{Context, Result, bail, ensure};
use kithrail_protocol::PORT;
use std::{
    io::{self, ErrorKind},
    os::unix::net::UnixStream,
    path::Path,
    process::Child,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream as Socket,
    time::{sleep, sleep_until, timeout},
};

const CHECK_INTERVAL: Duration = Duration::from_millis(100);
const ATTEMPT: Duration = Duration::from_secs(3);

pub(super) fn open(
    path: &Path,
    control: &UnixStream,
    process: &mut Child,
    deadline: Instant,
) -> Result<UnixStream> {
    // Nonblocking from connect onward, including a saturated listen queue.
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?
        .block_on(connect(
            control,
            deadline,
            || {
                if let Some(status) = process.try_wait()? {
                    bail!("guest launcher exited before boot ({status})")
                }
                Ok(())
            },
            || Socket::connect(path),
        ))
}

async fn connect(
    control: &UnixStream,
    deadline: Instant,
    mut running: impl FnMut() -> Result<()>,
    mut dial: impl AsyncFnMut() -> io::Result<Socket>,
) -> Result<UnixStream> {
    let mut check = || -> Result<()> {
        ensure!(!super::disconnected(control, 0), "execution interrupted");
        running()?;
        ensure!(
            Instant::now() < deadline,
            "timed out waiting for Firecracker"
        );
        Ok(())
    };
    // The muxer tries to read the command immediately on its first readable
    // event. Avoid formatting writes that split the prefix, port and newline.
    let request = format!("CONNECT {PORT}\n");
    loop {
        check()?;
        let result = {
            let attempt = timeout(ATTEMPT, async {
                let mut socket = dial().await?;
                socket.write_all(request.as_bytes()).await?;
                acknowledge(&mut socket).await?;
                Ok::<_, io::Error>(socket)
            });
            tokio::pin!(attempt);
            loop {
                tokio::select! {
                    biased;
                    _ = sleep_until(deadline.into()) => bail!("timed out waiting for Firecracker"),
                    result = &mut attempt => break result,
                    _ = sleep(CHECK_INTERVAL) => check()?,
                }
            }
        };
        check()?;
        match result {
            Ok(Ok(socket)) => {
                let socket = socket.into_std()?;
                socket.set_nonblocking(false)?;
                return Ok(socket);
            }
            // The socket may be missing, or Firecracker may drop the host
            // connection while the guest port has no listener. This can
            // happen before the first write or midway through the response.
            Ok(Err(error)) if !retryable(error.kind()) => {
                return Err(error).context("Firecracker vsock startup failed");
            }
            _ => sleep_until(deadline.min(Instant::now() + CHECK_INTERVAL).into()).await,
        }
    }
}

fn retryable(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::NotFound
            | ErrorKind::ConnectionRefused
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
            | ErrorKind::NotConnected
            | ErrorKind::UnexpectedEof
            | ErrorKind::Interrupted
            | ErrorKind::TimedOut
            | ErrorKind::WouldBlock
    )
}

// Firecracker docs/vsock.md specifies "OK <assigned host port>\n". The
// assigned port differs from PORT. Consume only the line, even when the
// first binary frame arrives in the same read-ready event.
async fn acknowledge(socket: &mut Socket) -> io::Result<()> {
    let invalid = || {
        io::Error::new(
            ErrorKind::InvalidData,
            "invalid Firecracker vsock acknowledgment",
        )
    };
    for expected in b"OK " {
        if socket.read_u8().await? != *expected {
            return Err(invalid());
        }
    }
    // Canonical unsigned decimal, at most ten digits. Exclude port zero and
    // the reserved VMADDR_PORT_ANY value.
    let mut port = 0_u32;
    loop {
        match socket.read_u8().await? {
            b'\n' if port != 0 && port != u32::MAX => return Ok(()),
            b'0' if port == 0 => return Err(invalid()),
            digit @ b'0'..=b'9' => {
                port = port
                    .checked_mul(10)
                    .and_then(|p| p.checked_add(u32::from(digit - b'0')))
                    .ok_or_else(invalid)?;
            }
            _ => return Err(invalid()),
        }
    }
}

#[cfg(test)]
#[path = "vsock_tests.rs"]
mod tests;
