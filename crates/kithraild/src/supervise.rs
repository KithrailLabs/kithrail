//! Explicit owner delegation. No paths, credentials or shell strings enter a
//! supervision request. Every remote operation addresses a project member.
use anyhow::Result;
use clap::Subcommand;
use kithrail_protocol::rpc;
use kithrail_runtime::SupervisionRequest;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Subcommand)]
pub(super) enum Action {
    /// Local only. List grants, expirations and recent decisions.
    List,
    /// On the target, preview a delegation and repeat with --approve.
    Grant {
        #[arg(long)]
        project: String,
        /// Public device identifier in this computer's operator group.
        #[arg(long)]
        controller: String,
        #[arg(long,default_value_t=60,value_parser=clap::value_parser!(u16).range(1..=10080))]
        minutes: u16,
        /// Also permit stopping all jobs on this computer. Resume remains local.
        #[arg(long)]
        allow_stop: bool,
        #[arg(long)]
        approve: Option<String>,
    },
    /// On the target, withdraw one exact grant. No connection is needed.
    Revoke {
        #[arg(long)]
        project: String,
        #[arg(long)]
        controller: String,
        /// Grant ID from supervise list.
        #[arg(long)]
        expected: String,
    },
    /// Obtain signed coarse capacity and active job count for the shared project.
    Inspect {
        #[arg(long)]
        project: String,
        #[arg(long)]
        device: String,
    },
    /// Preview the scope, then repeat with --approve within one minute.
    Stop {
        #[arg(long)]
        project: String,
        #[arg(long)]
        device: String,
        #[arg(long)]
        approve: Option<String>,
    },
}
impl Action {
    pub(super) fn execute(self, dir: &Path) -> Result<Value> {
        use SupervisionRequest as Request;
        let request = match self {
            Self::List => Request::List {},
            Self::Grant {
                project,
                controller,
                minutes,
                allow_stop,
                approve,
            } => Request::Grant {
                project,
                controller,
                minutes,
                allow_stop,
                approve,
            },
            Self::Revoke {
                project,
                controller,
                expected,
            } => Request::Revoke {
                project,
                controller,
                expected,
            },
            Self::Inspect { project, device } => Request::Inspect { project, device },
            Self::Stop {
                project,
                device,
                approve,
            } => Request::Stop {
                project,
                device,
                approve,
            },
        };
        rpc(dir, &json!({"op":"supervise","request":request}))
    }
}
