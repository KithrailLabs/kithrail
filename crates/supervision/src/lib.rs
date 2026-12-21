//! Lifetime of dedicated, disposable worker processes. The owning daemon
//! keeps the only reader of the output pipe until the worker has exited.
#![cfg(unix)]
use std::{
    fs::File,
    io,
    os::{
        fd::{AsFd, AsRawFd},
        unix::fs::FileTypeExt,
    },
    thread,
};

fn disconnected(output: &impl AsFd, timeout_ms: i32) -> io::Result<bool> {
    // Darwin requires a requested event even for HUP. POLLIN never fires
    // for ordinary data written to this one-way pipe's *write* end.
    let mut fd = libc::pollfd {
        fd: output.as_fd().as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: output stays open and poll borrows one initialized entry.
        if unsafe { libc::poll(&mut fd, 1, timeout_ms) } >= 0 {
            return Ok(fd.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Watch independently of guest reads, GPU work, and token generation.
/// Only for disposable child processes. Never call in the privileged
/// jailer service, which owns host resources and has its own cleanup path.
/// Standalone diagnostics can send output directly to a file or terminal.
pub fn watch_controller() -> io::Result<bool> {
    let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    if !output.metadata()?.file_type().is_fifo() {
        return Ok(false);
    }
    if disconnected(&output, 0)? {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    thread::Builder::new()
        .name("controller-watch".into())
        .spawn(move || {
            while matches!(disconnected(&output, -1), Ok(false)) {
                // Avoid spinning if a platform reports a spurious ready event.
                thread::sleep(std::time::Duration::from_millis(100));
            }
            // SAFETY: no Rust cleanup is safe on loss of the controlling process.
            // Another thread may hold stdout while waiting in a driver or guest.
            // Closing all descriptors also disconnects the Linux jailer service.
            unsafe { libc::_exit(1) }
        })?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn only_the_last_reader_controls_worker_lifetime() -> io::Result<()> {
        let (mut reader, mut writer) = io::pipe()?;
        let copy = reader.try_clone()?;
        assert!(!disconnected(&writer, 0)?);
        writer.write_all(b"progress")?;
        assert!(!disconnected(&writer, 10)?);
        let mut bytes = [0; 8];
        reader.read_exact(&mut bytes)?;
        assert_eq!(&bytes, b"progress");
        drop(reader);
        assert!(!disconnected(&writer, 10)?);
        writer.write_all(b"pending")?;
        drop(copy);
        assert!(disconnected(&writer, 1000)?);
        Ok(())
    }
}
