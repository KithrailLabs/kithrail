//! The initial reservation can precede a login check, a key-store prompt or
//! a thread startup. Recheck access at the last local step before sending a
//! billable request. Once writing starts, a lost reply must keep the hold.
use super::*;
use zeroize::Zeroizing;

pub(super) struct Dispatch<'a> {
    payment: Payment,
    cancel: CancellationToken,
    pub(super) stream: &'a Stream,
}

impl<'a> Dispatch<'a> {
    pub(super) fn new(payment: &Payment, cancel: &CancellationToken, stream: &'a Stream) -> Self {
        Self {
            payment: payment.clone(),
            cancel: cancel.clone(),
            stream,
        }
    }

    pub(super) fn start(self, provider: &str) -> Result<&'a Stream> {
        ensure!(!self.cancel.is_cancelled(), "provider request interrupted");
        self.payment.validate(provider, now())?;
        (self.stream)(Update::Dispatched);
        Ok(self.stream)
    }

    pub(super) async fn send(
        self,
        pipe: &mut (impl tokio::io::AsyncWrite + Unpin),
        provider: &str,
        body: &impl Serialize,
    ) -> Result<&'a Stream> {
        let line = frame(body)?;
        let stream = self.start(provider)?;
        pipe.write_all(&line).await?;
        Ok(stream)
    }

    #[cfg(test)]
    pub(super) fn fixture(stream: &'a Stream, paid: bool) -> Self {
        let account = "fixture".into();
        let expires = now() + 300;
        let payment = if paid {
            Payment::HardCap {
                account,
                expires,
                non_reloading: true,
                calls_per_statement: 1,
                ceiling_micros: 1000,
            }
        } else {
            Payment::Included {
                account,
                expires,
                overages_disabled: true,
            }
        };
        Self::new(&payment, &CancellationToken::new(), stream)
    }
}

fn frame(data: &impl Serialize) -> Result<Zeroizing<Vec<u8>>> {
    // Wipe on cancellation, early errors and success. Keep the API key
    // borrowed in the message and avoid copying it into a JSON tree.
    let mut line = Zeroizing::new(Vec::new());
    serde_json::to_writer(&mut *line, data)?;
    ensure!(line.len() <= 1_048_576, "oversized request");
    line.push(b'\n');
    Ok(line)
}

/// Discovery and session control never dispatch a generation.
pub(super) async fn send(child: &mut Child, data: &impl Serialize) -> Result<()> {
    let line = frame(data)?;
    child
        .stdin
        .as_mut()
        .context("provider closed")?
        .write_all(&line)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn interrupted_and_expired_routes_never_mark_a_billable_request() -> Result<()> {
        let count = Arc::new(AtomicUsize::new(0));
        let observed = count.clone();
        let stream: Stream = Arc::new(move |update| {
            assert!(matches!(update, Update::Dispatched));
            observed.fetch_add(1, Ordering::Relaxed);
        });
        for provider in ["claude", "codex", "cursor"] {
            let pending = || Dispatch::fixture(&stream, provider != "codex");
            let interrupted = pending();
            interrupted.cancel.cancel();
            assert!(interrupted.start(provider).is_err());
            let mut late = pending();
            match &mut late.payment {
                Payment::HardCap { expires, .. } | Payment::Included { expires, .. } => {
                    *expires = now()
                }
                _ => unreachable!(),
            }
            assert!(late.start(provider).is_err());
            assert_eq!(count.load(Ordering::Relaxed), 0);
            let _ = pending().start(provider)?;
            assert_eq!(count.swap(0, Ordering::Relaxed), 1);
        }
        Ok(())
    }

    #[tokio::test]
    async fn oversized_frames_do_not_dispatch_or_write() -> Result<()> {
        let mut pipe = Vec::new();
        let stream: Stream = Arc::new(|_| panic!("oversized request reached dispatch"));
        let err = Dispatch::fixture(&stream, true)
            .send(&mut pipe, "cursor", &"x".repeat(1_048_576))
            .await;
        assert!(err.is_err_and(|e| e.to_string().contains("oversized")));
        assert!(pipe.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn failure_after_writing_starts_keeps_the_reservation() -> Result<()> {
        let (mut pipe, server) = tokio::io::duplex(32);
        drop(server);
        let count = Arc::new(AtomicUsize::new(0));
        let observed = count.clone();
        let stream: Stream = Arc::new(move |update| {
            if matches!(update, Update::Dispatched) {
                observed.fetch_add(1, Ordering::Relaxed);
            }
        });
        assert!(
            Dispatch::fixture(&stream, false)
                .send(&mut pipe, "codex", &"turn")
                .await
                .is_err()
        );
        assert_eq!(count.load(Ordering::Relaxed), 1);
        Ok(())
    }
}
