//! Bound memory independently for stdout and stderr. Keep enough context
//! from both ends to diagnose long builds. An incomplete stream is never
//! admissible as passing evidence, even when a process exits successfully.
use std::{
    io::{ErrorKind, Read},
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 192 * 1024;
const HEAD: usize = 32 * 1024;
const MARKER: &[u8] = b"\n[Kithrail omitted the middle of this stream]\n";
const TAIL: usize = LIMIT - HEAD - MARKER.len();

pub(crate) fn drain(input: impl Read) -> (String, bool) {
    drain_signalling(input, None)
}

/// Match raw stdout at a newline, even across reads. Only search the bounded
/// log prefix. A missing, failed or truncated stream cannot qualify a check.
pub(crate) fn drain_signalling(
    mut input: impl Read,
    mut cue: Option<(&str, &AtomicBool)>,
) -> (String, bool) {
    let mut line = 0;
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    let mut pos = 0;
    let mut omitted = false;
    let mut failed = false;
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => {
                failed = true;
                break;
            }
        };
        let count = n.min(LIMIT - bytes.len());
        let offset = bytes.len();
        bytes.extend_from_slice(&buf[..count]);
        if let Some((expected, ready)) = cue {
            for (index, byte) in buf[..count].iter().enumerate() {
                if *byte == b'\n' {
                    let end = offset + index;
                    let raw = &bytes[line..end];
                    if raw.strip_suffix(b"\r").unwrap_or(raw) == expected.as_bytes() {
                        ready.store(true, Ordering::Release);
                        cue = None;
                        break;
                    }
                    line = end + 1;
                }
            }
        }
        if n == count {
            continue;
        }
        // The original buffer is full. Reuse its suffix as a circular log.
        omitted = true;
        let suffix = &mut bytes[LIMIT - TAIL..];
        let extra = &buf[count..n];
        let first = extra.len().min(TAIL - pos);
        suffix[pos..pos + first].copy_from_slice(&extra[..first]);
        suffix[..extra.len() - first].copy_from_slice(&extra[first..]);
        pos = (pos + extra.len()) % TAIL;
    }
    if omitted {
        bytes[HEAD..HEAD + MARKER.len()].copy_from_slice(MARKER);
        bytes[LIMIT - TAIL..].rotate_left(pos);
    }
    if failed {
        const INTERRUPTED: &[u8] = b"\n[Kithrail could not finish reading this stream]\n";
        bytes.truncate(LIMIT - INTERRUPTED.len());
        bytes.extend_from_slice(INTERRUPTED);
    }
    (
        String::from_utf8_lossy(&bytes).into_owned(),
        omitted || failed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Error};

    #[test]
    fn captures_exactly_to_limit_and_preserves_both_ends_on_overflow() {
        for n in [
            0,
            42,
            LIMIT - 1,
            LIMIT,
            LIMIT + 1,
            LIMIT + 8191,
            LIMIT + TAIL,
            LIMIT + 3 * TAIL + 19,
        ] {
            let raw = (0..n).map(|i| b'A' + (i % 26) as u8).collect::<Vec<_>>();
            let (out, incomplete) = drain(&raw[..]);
            assert_eq!(incomplete, n > LIMIT);
            if incomplete {
                assert_eq!(out.len(), LIMIT);
                assert_eq!(&out.as_bytes()[..HEAD], &raw[..HEAD]);
                assert_eq!(&out.as_bytes()[HEAD..HEAD + MARKER.len()], MARKER);
                assert_eq!(&out.as_bytes()[LIMIT - TAIL..], &raw[n - TAIL..]);
            } else {
                assert_eq!(out.as_bytes(), &raw[..]);
            }
        }
    }

    #[test]
    fn capture_needs_an_exact_complete_line_in_the_bounded_stream() {
        let tag = "scene ready";
        // Place the beginning of the cue in the last two bytes of the read.
        let prefix = "x".repeat(8189) + "\n";
        for (tail, signal) in [
            ("scene ready\n", true),
            ("scene ready\r\nnext\n", true),
            ("scene ready", false),
            ("scene ready\r", false),
            ("scene ready \n", false),
            ("scene ready tomorrow\n", false),
            ("other scene ready\n", false),
            ("SCENE READY\n", false),
        ] {
            let ready = AtomicBool::new(false);
            let data = prefix.clone() + tail;
            let result = drain_signalling(data.as_bytes(), Some((tag, &ready)));
            assert_eq!(result, (data, false));
            assert_eq!(ready.load(Ordering::Acquire), signal);
        }
        let data = "x".repeat(LIMIT) + "\nscene ready\n";
        let ready = AtomicBool::new(false);
        assert!(drain_signalling(data.as_bytes(), Some((tag, &ready))).1);
        assert!(!ready.load(Ordering::Acquire));
    }

    struct Unreliable(bool);
    impl Read for Unreliable {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.0 {
                return Err(Error::new(ErrorKind::BrokenPipe, "lost output"));
            }
            self.0 = true;
            buf[..3].copy_from_slice(b"ok!");
            Ok(3)
        }
    }
    #[test]
    fn a_read_error_is_not_a_clean_end_of_stream() {
        let (text, incomplete) = drain(Unreliable(false));
        assert!(incomplete && text.starts_with("ok!") && text.contains("could not finish"));
    }
}
