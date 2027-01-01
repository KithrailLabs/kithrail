//! Keep the polling deadline local. The daemon answers a single read-only
//! sample each time and never holds a scheduler lock while waiting.
use super::*;
use crate::rewards::ReservedExport;
use kithrail_runtime::FarmInspection;
use std::{sync::mpsc, thread, time::Instant};

const INTERVAL: Duration = Duration::from_millis(250);

fn wait(
    timeout: Duration,
    mut sample: impl FnMut() -> Result<Value> + Send + 'static,
) -> Result<Value> {
    let started = Instant::now();
    // A zero wait still allows one RPC. Bound that exchange too, even if
    // the daemon stops responding. Only the caller can publish a file.
    let budget = if timeout.is_zero() {
        Duration::from_secs(5)
    } else {
        timeout
    };
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new().spawn(move || {
        let mut poll = || -> Result<Value> {
            loop {
                let reply = sample()?;
                if reply != json!({"pending":true}) {
                    return Ok(reply);
                }
                ensure!(!timeout.is_zero(), "no active funded lease");
                thread::sleep(INTERVAL.min(timeout.saturating_sub(started.elapsed())));
                ensure!(started.elapsed() < timeout, "funded lease wait expired");
            }
        };
        let _ = tx.send(poll());
    })?;
    rx.recv_timeout(budget.saturating_sub(started.elapsed()))
        .context("funded lease wait expired")?
}

fn export(
    inspect: &Path,
    output: &Path,
    wait_seconds: u16,
    mut call: impl FnMut(&FarmRequest) -> Result<Value> + Send + 'static,
) -> Result<Value> {
    ensure!(wait_seconds <= 3600, "funded lease wait exceeds one hour");
    let inspection: FarmInspection = serde_json::from_slice(&private_input(inspect, 16 * 1024)?)
        .map_err(|_| anyhow::anyhow!("invalid private inspection"))?;
    let file = ReservedExport::new(output)?;
    let request = FarmRequest::Accepted {
        inspection: Box::new(inspection.clone()),
    };
    let reply = wait(Duration::from_secs(wait_seconds.into()), move || {
        call(&request)
    })?;
    file.publish_bytes(&inspection.checked_acceptance(reply)?)?;
    Ok(json!({"saved":true,"dispatch_authorized":false,"payment_authorized":false}))
}

pub(super) fn run(home: &Path, inspect: &Path, output: &Path, wait_seconds: u16) -> Result<Value> {
    let home = home.to_owned();
    export(inspect, output, wait_seconds, move |request| {
        rpc(&home, &json!({"op":"farm","request":request}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    use kithrail_core::{digest, now};
    use kithrail_identity::Identity;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn funded_acceptance_retries_only_pending_and_bounds_the_wait() -> Result<()> {
        #[derive(Parser)]
        struct Input {
            #[command(subcommand)]
            action: Action,
        }
        let args = [
            "farm",
            "accepted",
            "--inspect",
            "inspection",
            "--output",
            "receipt",
        ];
        assert!(matches!(
            Input::try_parse_from(args)?.action,
            Action::Accepted {
                wait_seconds: 0,
                ..
            }
        ));
        for (seconds, ok) in [("0", true), ("3600", true), ("3601", false), ("-1", false)] {
            assert_eq!(
                Input::try_parse_from(args.into_iter().chain(["--wait-seconds", seconds])).is_ok(),
                ok
            );
        }
        let count = Arc::new(AtomicUsize::new(0));
        for (wait_for, fail) in [(Duration::ZERO, false), (Duration::from_secs(10), true)] {
            let calls = count.clone();
            let result = wait(wait_for, move || {
                calls.fetch_add(1, Ordering::Relaxed);
                ensure!(!fail, "stopped");
                Ok(json!({"pending":true}))
            });
            assert!(result.is_err());
        }
        assert_eq!(count.load(Ordering::Relaxed), 2);
        // Simulate a control connection that never answers in time.
        let (release, stall) = mpsc::channel();
        let result = wait(Duration::from_millis(25), move || {
            stall.recv_timeout(Duration::from_secs(5))?;
            Ok(json!({"late":true}))
        });
        let _ = release.send(());
        assert!(result.is_err());
        Ok(())
    }

    #[test]
    fn funded_acceptance_exports_only_the_verified_private_receipt() -> Result<()> {
        // Reconstruct independently with the field order used by Network.
        #[derive(serde::Serialize)]
        struct Sample {
            version: u16,
            device: String,
            inspection: String,
            lease_id: String,
            permit: String,
            checked_at: u64,
            expires_at: u64,
        }
        let local = Identity::generate();
        let inspect: FarmInspection = serde_json::from_value(json!({
            "version":1, "device":local.id(), "signer":Identity::generate().id(),
            "project":"guide", "objective":"sort", "agent":digest(&"agent"),
            "scope":digest(&"scope"), "kind":"implement", "mode":"funded"
        }))?;
        let folder = tempfile::tempdir()?;
        let source = folder.path().join("inspection");
        let out = folder.path().join("confirmation");
        kithrail_store::save_private(&source, serde_json::to_vec(&inspect)?.as_slice())?;
        let statement = |at| {
            local.sign(
                "kithrail/farm/funded-acceptance/v1",
                Sample {
                    version: 1,
                    device: local.id(),
                    inspection: digest(&inspect),
                    lease_id: digest(&"lease"),
                    permit: digest(&"permit"),
                    checked_at: at,
                    expires_at: at + 60,
                },
            )
        };
        let stale = serde_json::to_value(statement(now() - 10))?;
        assert!(export(&source, &out, 0, move |_| Ok(stale.clone())).is_err());
        assert!(!out.try_exists()?);
        let current = statement(now());
        let value = serde_json::to_value(&current)?;
        let mut first = true;
        let status = export(&source, &out, 3, move |request| {
            ensure!(matches!(request, FarmRequest::Accepted { .. }));
            if std::mem::take(&mut first) {
                return Ok(json!({"pending":true}));
            }
            Ok(value.clone())
        })?;
        assert_eq!(
            status,
            json!({"saved":true,"dispatch_authorized":false,"payment_authorized":false})
        );
        assert_eq!(private_input(&out, 4096)?, serde_json::to_vec(&current)?);
        assert!(export(&source, &out, 0, |_| panic!("must reserve before RPC")).is_err());
        assert_eq!(private_input(&out, 4096)?, serde_json::to_vec(&current)?);
        assert_eq!(std::fs::read_dir(folder.path())?.count(), 2);
        Ok(())
    }
}
