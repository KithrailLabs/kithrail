use super::*;
use std::{
    cell::Cell,
    future::ready,
    io::{Read, Write},
};

fn later() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

#[tokio::test]
async fn closed_connect_and_truncated_ack_retry_before_one_payload() -> Result<()> {
    let (control, _owner) = UnixStream::pair()?;
    let (closed, gone) = Socket::pair()?;
    drop(gone); // Force EPIPE on the very first CONNECT write.
    let (truncated, mut early) = Socket::pair()?;
    early.write_all(b"OK 1073741824").await?;
    early.shutdown().await?; // EOF after a plausible port, without LF.
    let (last, mut guest) = Socket::pair()?;
    let mut sockets = [closed, truncated, last].into_iter();
    let startup = connect(
        &control,
        later(),
        || Ok(()),
        || ready(Ok(sockets.next().expect("unexpected extra attempt"))),
    );
    let reply = async {
        let expected = format!("CONNECT {PORT}\n");
        for stream in [&mut early, &mut guest] {
            let mut request = vec![0; expected.len()];
            stream.read_exact(&mut request).await?;
            assert_eq!(request, expected.as_bytes());
        }
        // The ACK can arrive fragmented, with binary data already queued
        // behind its final byte. The assigned host port is not the guest's.
        guest.write_all(b"OK 10737").await?;
        tokio::task::yield_now().await;
        guest.write_all(b"41824\n\x00\x00\x00\x01X").await?;
        Ok::<_, anyhow::Error>(())
    };
    let (mut stream, ()) = tokio::try_join!(startup, reply)?;
    assert!(sockets.next().is_none());
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut frame = [0; 5];
    stream.read_exact(&mut frame)?;
    assert_eq!(&frame, b"\x00\x00\x00\x01X");
    stream.write_all(b"payload")?;
    let mut payload = [0; 7];
    guest.read_exact(&mut payload).await?;
    assert_eq!(&payload, b"payload");
    drop(guest);
    assert_eq!(stream.read(&mut frame)?, 0);
    Ok(())
}

#[tokio::test]
async fn malformed_ack_and_permanent_dial_errors_do_not_retry() -> Result<()> {
    let (control, _owner) = UnixStream::pair()?;
    for line in [
        "OK \n",
        "OK 0\n",
        "OK 01\n",
        "OK +9\n",
        "OK -8\n",
        "OK 9 \n",
        "OK 9\r\n",
        "ok 9\n",
        "OK 4294967295\n",
        "OK 4294967296\n",
        "OK 12345678901234567890123456789012345678901234567890",
    ] {
        let (client, mut guest) = Socket::pair()?;
        guest.write_all(line.as_bytes()).await?;
        let mut once = Some(client);
        let error = connect(
            &control,
            later(),
            || Ok(()),
            || ready(Ok(once.take().expect("malformed ACK retried"))),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            ErrorKind::InvalidData,
            "{line:?}"
        );
    }
    let mut calls = 0;
    let error = connect(
        &control,
        later(),
        || Ok(()),
        || {
            calls += 1;
            ready(Err(io::Error::from(ErrorKind::PermissionDenied)))
        },
    )
    .await
    .unwrap_err();
    assert_eq!(calls, 1);
    assert_eq!(
        error.downcast_ref::<io::Error>().unwrap().kind(),
        ErrorKind::PermissionDenied
    );
    Ok(())
}

#[tokio::test]
async fn stalled_ack_obeys_the_absolute_boot_deadline() -> Result<()> {
    let (control, _owner) = UnixStream::pair()?;
    let (client, mut guest) = Socket::pair()?;
    guest.write_all(b"OK 1073741824").await?;
    let mut once = Some(client);
    let deadline = Instant::now() + Duration::from_millis(50);
    let waiting = connect(
        &control,
        deadline,
        || Ok(()),
        || ready(Ok(once.take().expect("stalled ACK retried past deadline"))),
    );
    let error = timeout(Duration::from_secs(2), waiting).await?.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("timed out waiting for Firecracker")
    );
    Ok(())
}

#[tokio::test]
async fn stalled_ack_observes_owner_disconnect_and_launcher_exit() -> Result<()> {
    for cancel in [true, false] {
        let (control, owner) = UnixStream::pair()?;
        let (client, mut guest) = Socket::pair()?;
        let mut once = Some(client);
        let mut owner = Some(owner);
        let running = Cell::new(true);
        let waiting = connect(
            &control,
            later(),
            || {
                ensure!(running.get(), "guest launcher exited before boot");
                Ok(())
            },
            || ready(Ok(once.take().expect("interrupted handshake retried"))),
        );
        let interrupt = async {
            let mut request = vec![0; format!("CONNECT {PORT}\n").len()];
            guest.read_exact(&mut request).await?;
            if cancel {
                drop(owner.take());
            } else {
                running.set(false);
            }
            Ok::<_, io::Error>(())
        };
        let (result, interrupted) = timeout(Duration::from_secs(2), async {
            tokio::join!(waiting, interrupt)
        })
        .await?;
        interrupted?;
        let expected = if cancel {
            "execution interrupted"
        } else {
            "guest launcher exited before boot"
        };
        assert_eq!(result.unwrap_err().to_string(), expected);
    }
    Ok(())
}
