//! Standing consent is local. Project membership is encrypted for one
//! device. A scheduler receives only the typed listing and base scope.
use anyhow::{Result, ensure};
use kithrail_identity::Signed;
use kithrail_protocol::rpc;
use kithrail_runtime::{
    PUBLIC_DELIVERY_LIMIT, PublicTaskListing, PublicWorkRequest as Request,
    farm_files::private_input,
};
use kithrail_store::save_private;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(clap::Subcommand)]
pub(super) enum Action {
    Status,
    /// Read the public work digest before negotiating financial terms.
    Describe {
        #[arg(long)]
        project: String,
        #[arg(long)]
        objective: String,
        #[arg(long)]
        revision: u32,
    },
    /// Review a new policy. Repeat with its short-lived approval to enable.
    Authorize {
        #[arg(long)]
        policy: PathBuf,
        #[arg(long)]
        approve: Option<String>,
    },
    Pause,
    Resume,
    /// Stop one public assignment or disable and revoke all public pickup.
    Revoke {
        #[arg(long)]
        project: Option<String>,
    },
    /// Publisher only. Sign a private contact for a specific worker device.
    Source {
        #[arg(long)]
        device: String,
        #[arg(long, default_value_t = 24)]
        hours: u16,
        #[arg(long)]
        output: PathBuf,
    },
    /// Allow the intended recipient to fetch this authorized task directly.
    Queue {
        #[arg(long)]
        offer: PathBuf,
        /// Optional standalone listing for separate funding verification.
        #[arg(long)]
        listing: Option<PathBuf>,
    },
    /// List nonexpired queued offers on this publisher.
    Outbox,
    /// Stop future fetches. Existing memberships require separate revocation.
    Withdraw {
        #[arg(long)]
        listing: String,
    },
    /// Publisher only. Package one existing execution grant and a signed task.
    Issue {
        #[arg(long)]
        offer: PathBuf,
        #[arg(long)]
        output: PathBuf,
        /// Optional listing without the private invitation or contact.
        #[arg(long)]
        listing: Option<PathBuf>,
    },
    /// Deliver one private envelope directly, using the same rules as the inbox.
    Receive {
        #[arg(long)]
        input: PathBuf,
    },
    /// Export the signed listing and base scope for a scheduled assignment.
    Binding {
        #[arg(long)]
        project: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

impl Action {
    pub(super) fn execute(self, home: &Path) -> Result<Value> {
        let send = |request: Request| rpc(home, &json!({"op":"public_work","request":request}));
        let request = match self {
            Self::Status => Request::Status,
            Self::Describe {
                project,
                objective,
                revision,
            } => Request::Describe {
                project,
                objective,
                revision,
            },
            Self::Authorize { policy, approve } => Request::Authorize {
                rules: serde_json::from_slice(&private_input(&policy, 16 * 1024)?)?,
                approval: approve,
            },
            Self::Pause => Request::Pause,
            Self::Resume => Request::Resume,
            Self::Revoke { project } => Request::Revoke { project },
            Self::Source {
                device,
                hours,
                output,
            } => {
                let pin = send(Request::Source { device, hours })?;
                let data = serde_json::to_vec(&pin)?;
                ensure!(data.len() <= 4096, "source contact too large");
                save_private(&output, data.as_slice())?;
                return Ok(
                    json!({"output":output,"publisher":pin["value"]["publisher"],
                    "device":pin["value"]["device"],"expires_at":pin["value"]["expires_at"]}),
                );
            }
            Self::Queue { offer, listing } => {
                let queued = send(Request::Queue {
                    offer: serde_json::from_slice(&private_input(&offer, 4096)?)?,
                })?;
                let signed: Signed<PublicTaskListing> =
                    serde_json::from_value(queued["listing"].clone())?;
                let id = signed.hash();
                ensure!(queued["id"] == id, "different queued listing");
                if let Some(path) = &listing {
                    save_private(path, serde_json::to_vec(&signed)?.as_slice())?;
                }
                return Ok(json!({"listing":id,"duplicate":queued["duplicate"],
                    "expires_at":queued["listing"]["value"]["expires_at"],"output":listing}));
            }
            Self::Outbox => Request::Outbox,
            Self::Withdraw { listing } => Request::Withdraw { listing },
            Self::Receive { input } => Request::Receive {
                delivery: serde_json::from_slice(&private_input(&input, PUBLIC_DELIVERY_LIMIT)?)?,
            },
            Self::Binding { project, output } => {
                let result = send(Request::Binding { project })?;
                if let Some(path) = output {
                    save_private(&path, serde_json::to_vec(&result)?.as_slice())?;
                    return Ok(json!({"output":path}));
                }
                return Ok(result);
            }
            Self::Issue {
                offer,
                output,
                listing,
            } => {
                let raw = send(Request::Issue {
                    offer: serde_json::from_slice(&private_input(&offer, 4096)?)?,
                })?;
                let envelope = serde_json::to_vec(&raw)?;
                let signed: Signed<PublicTaskListing> =
                    serde_json::from_value(raw["listing"].clone())?;
                let id = signed.hash();
                ensure!(
                    envelope.len() <= PUBLIC_DELIVERY_LIMIT,
                    "private delivery exceeds limit"
                );
                save_private(&output, envelope.as_slice())?;
                if let Some(path) = listing {
                    save_private(&path, serde_json::to_vec(&signed)?.as_slice())?;
                }
                return Ok(
                    json!({"listing":id,"filename":format!("{id}.offer.json"),"output":output}),
                );
            }
        };
        send(request)
    }
}
