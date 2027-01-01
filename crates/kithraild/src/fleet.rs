//! Private-workforce CLI and foreground owner LAN transport.
//! The daemon never handles a phrase, account key or signing operation.
mod lan;
use crate::rewards::{ReservedExport, read_payload};
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use kithrail_protocol::rpc;
use kithrail_runtime::{FleetRequest as Request, Runtime};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::time::{Instant, sleep};

#[derive(Subcommand)]
pub(super) enum Action {
    /// Show fresh and last-known agents on approved devices, without wallet credentials.
    Status,
    /// Save a five-minute request to review in your separate, disposable test wallet.
    Prepare {
        #[arg(long)]
        output: PathBuf,
    },
    /// Allow encrypted read-only reports with devices approved by this test wallet.
    Enable {
        #[arg(long)]
        response: PathBuf,
        #[arg(long)]
        chain_id: u64,
        /// Independently compare this public address in the wallet.
        #[arg(long)]
        address: String,
    },
    /// Stop local sharing, forget other devices and cancel any pending approval.
    Disable,
    /// Drop a device and stop addressing reports to it on this installation.
    Block {
        #[arg(long)]
        id: String,
    },
}

impl Action {
    pub(super) fn execute(self, home: &Path) -> Result<Value> {
        let submit = |request: Request| rpc(home, &json!({"op":"fleet", "request":request}));
        match self {
            Self::Status => submit(Request::Status {}),
            Self::Prepare { output } => {
                let file = ReservedExport::new(&output)?;
                let view = submit(Request::Prepare {})?;
                let raw = view["pending"]
                    .as_str()
                    .context("Missing workforce request.")?;
                let request = kithrail_fleet::preview(raw, kithrail_core::now())
                    .map_err(anyhow::Error::msg)?;
                ensure!(
                    request.kind == kithrail_fleet::Kind::Computer
                        && request.device == view["local_id"],
                    "Wrong workforce request."
                );
                let mut exported = file.publish_bytes(raw.as_bytes())?;
                exported["device"] = json!(request.device);
                exported["expires_at"] = json!(request.expires_at);
                Ok(exported)
            }
            Self::Enable {
                response,
                chain_id,
                address,
            } => {
                let approval =
                    read_payload::<kithrail_fleet::Receipt>(&response, 4096, "workforce approval")?;
                submit(Request::Enable {
                    receipt: serde_json::to_string(&approval)?,
                    chain_id,
                    address,
                })
            }
            Self::Disable => submit(Request::Disable {}),
            Self::Block { id } => submit(Request::Block { id }),
        }
    }
}

// Never start discovery without the separate workforce approval. A change
// to consent drops the listener, buffered frames and active writers. The
// generation is also checked when work returns from the blocking pool.
pub(super) async fn run(rt: Arc<Runtime>) {
    let mut consent = rt.fleet_changes();
    while rt.fleet_direct() {
        consent.borrow_and_update();
        if !rt.fleet_ready() {
            tokio::select! {
                _ = rt.stop.cancelled() => break,
                _ = consent.changed() => continue,
                // A clock correction can make an existing approval current
                // without another consent event. No listener until ready.
                _ = sleep(Duration::from_secs(30)) => continue,
            }
        }
        let Ok(mut link) = lan::open(rt.db.clone()) else {
            tokio::select! {
                _ = rt.stop.cancelled() => break,
                _ = consent.changed() => continue,
                _ = sleep(Duration::from_secs(30)) => continue,
            }
        };
        let mut refresh = Instant::now();
        while !consent.has_changed().unwrap_or(true) && rt.fleet_ready() {
            // Cap per-poll work. Reject unrelated broadcasts silently.
            let incoming = (0..8).map_while(|_| link.take()).collect::<Vec<_>>();
            if !incoming.is_empty() || Instant::now() >= refresh {
                let source = rt.clone();
                let due = Instant::now() >= refresh;
                let work = tokio::task::spawn_blocking(move || {
                    for wire in incoming {
                        let _ = source.fleet_receive(&wire);
                    }
                    due.then(|| source.fleet_publish())
                });
                let result = tokio::select! {
                    biased;
                    _ = rt.stop.cancelled() => return,
                    _ = consent.changed() => break,
                    result = work => result,
                };
                match result {
                    Ok(Some(Ok((at, wire)))) => {
                        if !rt.fleet_ready()
                            || consent.has_changed().unwrap_or(true)
                            || link.offer(at, wire).is_err()
                        {
                            break;
                        }
                        refresh = Instant::now() + Duration::from_secs(20);
                    }
                    Ok(None) => (),
                    _ => {
                        // Drop old offers before backoff. Never advertise a
                        // failed projection as an empty, healthy workforce.
                        drop(link);
                        tokio::select! {
                            _ = rt.stop.cancelled() => return,
                            _ = consent.changed() => (),
                            _ = sleep(Duration::from_secs(10)) => (),
                        }
                        break;
                    }
                }
            }
            tokio::select! {
                _ = rt.stop.cancelled() => return,
                _ = consent.changed() => break,
                _ = sleep(Duration::from_secs(2)) => (),
            }
        }
    }
}
