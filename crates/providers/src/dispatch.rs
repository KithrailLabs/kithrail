//! The initial reservation can precede a login check, a key-store prompt or
//! a thread startup. Recheck access at the last local step before sending a
//! billable request. Once writing starts, a lost reply must keep the hold.
use super::*;
use std::sync::{Weak, atomic::AtomicBool};
use zeroize::Zeroizing;

// Private construction and a weak reference to this exact invocation stop
// an error from a different call from releasing a reservation. Never
// persist a receipt or keep an adapter's callback alive.
#[derive(Debug)]
struct BeforeDispatch {
    stream: Option<Weak<dyn Fn(Update) + Send + Sync>>,
    cause: anyhow::Error,
}

impl std::fmt::Display for BeforeDispatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.cause, f)
    }
}
impl std::error::Error for BeforeDispatch {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.cause.as_ref())
    }
}

/// A built-in adapter exited before the first possible billable write.
/// Callers must also rule out observed delivery or output and use a fresh
/// stream for every invocation. A missing event is never a receipt.
pub fn confirmed_unsent(error: &mut anyhow::Error, stream: &mut Stream) -> bool {
    let Some(receipt) = error
        .downcast_mut::<BeforeDispatch>()
        .and_then(|proof| proof.stream.take())
    else {
        return false;
    };
    let matches = receipt.ptr_eq(&Arc::downgrade(stream));
    drop(receipt);
    // Acquire exclusive access before reading the observed delivery flags.
    // Even a retained weak reference could permit a late callback.
    matches && Arc::get_mut(stream).is_some()
}

#[derive(Default)]
pub(super) struct Delivery(AtomicBool);
impl Delivery {
    pub(super) fn finish(&self, stream: &Stream, error: anyhow::Error) -> anyhow::Error {
        if self.0.load(Ordering::Acquire)
            || error.is::<tokio::time::error::Elapsed>()
            || error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
            || error.is::<InvalidOutput>()
        {
            return error;
        }
        BeforeDispatch {
            stream: Some(Arc::downgrade(stream)),
            cause: error,
        }
        .into()
    }
}

pub(super) struct Dispatch<'a> {
    payment: Payment,
    cancel: CancellationToken,
    pub(super) stream: &'a Stream,
    pub(super) login: Option<&'a LoginCheck>,
    delivery: Option<&'a Delivery>,
}

impl<'a> Dispatch<'a> {
    pub(super) fn new(
        payment: &Payment,
        cancel: &CancellationToken,
        stream: &'a Stream,
        delivery: &'a Delivery,
    ) -> Self {
        Self {
            payment: payment.clone(),
            cancel: cancel.clone(),
            stream,
            login: None,
            delivery: Some(delivery),
        }
    }

    pub(super) fn verify_login(mut self, check: Option<&'a LoginCheck>) -> Self {
        self.login = check;
        self
    }

    pub(super) fn start(self, provider: &str) -> Result<&'a Stream> {
        ensure!(!self.cancel.is_cancelled(), "provider request interrupted");
        self.payment.validate(provider, now())?;
        if let Some(delivery) = self.delivery {
            delivery.0.store(true, Ordering::Release);
        }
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
        Self {
            payment,
            cancel: CancellationToken::new(),
            stream,
            login: None,
            delivery: None,
        }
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

    #[tokio::test]
    async fn cancellation_before_preflight_is_confirmed_for_each_hosted_route() -> Result<()> {
        let path = std::env::temp_dir().join("unused-adapter");
        let prompt = Prompt {
            system: "Fixture".into(),
            prompt: "Fixture".into(),
            schema: Some(serde_json::json!({"type":"object"})),
            max_tokens: 12,
        };
        for endpoint in [
            Endpoint::Codex {
                executable: path.clone(),
                home: path.clone(),
            },
            Endpoint::Claude,
            Endpoint::ClaudeCode { home: path.clone() },
            Endpoint::Cursor {
                node: path.clone(),
                adapter: path.clone(),
            },
        ] {
            let mut stream: Stream = Arc::new(|_| panic!("cancelled request reached a transport"));
            let payment = match &endpoint {
                Endpoint::ClaudeCode { .. } => Payment::Included {
                    account: CLAUDE_PERSONAL.into(),
                    overages_disabled: true,
                    expires: now() + 300,
                },
                _ => Dispatch::fixture(&stream, matches!(&endpoint, Endpoint::Claude)).payment,
            };
            let adapter = Adapter::new(Binding {
                generation: None,
                id: "fixture".into(),
                endpoint,
                payment,
                model: "fixture".into(),
                family: "test".into(),
                context: 8192,
                skills: BTreeSet::new(),
                projects: BTreeSet::new(),
                disabled: true,
            })?;
            let stop = CancellationToken::new();
            stop.cancel();
            let mut error = adapter
                .generate(&prompt, &stop, stream.clone())
                .await
                .unwrap_err();
            assert!(confirmed_unsent(&mut error, &mut stream));
        }
        Ok(())
    }

    #[test]
    fn unsent_receipts_are_bound_to_one_call_and_end_at_first_write() -> Result<()> {
        for provider in ["claude", "codex", "cursor"] {
            let mut stream = discard();
            let payment = Dispatch::fixture(&stream, provider != "codex").payment;
            let delivery = Delivery::default();
            let stop = CancellationToken::new();
            stop.cancel();
            let interrupted = |stream: &Stream| {
                let error = Dispatch::new(&payment, &stop, stream, &delivery)
                    .start(provider)
                    .err()
                    .expect("cancelled before sending");
                delivery.finish(stream, error)
            };
            let mut proof = interrupted(&stream);
            assert!(confirmed_unsent(&mut proof, &mut stream));
            assert!(!confirmed_unsent(&mut proof, &mut stream));
            assert!(!confirmed_unsent(&mut interrupted(&stream), &mut discard()));
            let retained = stream.clone();
            assert!(!confirmed_unsent(&mut interrupted(&stream), &mut stream));
            drop(retained);
            let weak = Arc::downgrade(&stream);
            assert!(!confirmed_unsent(&mut interrupted(&stream), &mut stream));
            drop(weak);
            let timeout = std::io::Error::from(std::io::ErrorKind::TimedOut);
            assert!(!confirmed_unsent(
                &mut delivery.finish(&stream, timeout.into()),
                &mut stream
            ));
            let _ = Dispatch::new(&payment, &CancellationToken::new(), &stream, &delivery)
                .start(provider)?;
            // The first write may be live even when the next request is
            // cancelled before dispatch and no completion is returned.
            assert!(!confirmed_unsent(&mut interrupted(&stream), &mut stream));
        }
        Ok(())
    }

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
