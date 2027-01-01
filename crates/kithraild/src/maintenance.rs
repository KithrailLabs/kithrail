//! Owner-only renewal controls. Ordinary discovery works without this grant.
use super::*;

#[derive(clap::Args)]
pub(super) struct Limits {
    project: String,
    /// Extra suggestions after the first one. A fresh grant is required after them.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=8))]
    count: u8,
    /// Duration starting at authorization, including time spent offline.
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..=168))]
    hours: u16,
    /// Minimum time after each adopted suggestion.
    #[arg(long,value_parser=clap::value_parser!(u8).range(1..=24))]
    cooldown_hours: u8,
}

impl Limits {
    fn request(self, approval: Option<String>) -> Value {
        json!({"op":"renewal_window","project":self.project,"approval":approval,
            "terms":{"count":self.count,"hours":self.hours,"cooldown_hours":self.cooldown_hours}})
    }
}

#[derive(clap::Subcommand)]
pub(super) enum Maintenance {
    /// Show any active grant and the next condition for a suggestion.
    Status { project: String },
    /// Review these exact limits before signing. This command makes no changes.
    Inspect(Limits),
    /// Sign the limits from inspect with its matching approval.
    Enable {
        #[command(flatten)]
        limits: Limits,
        #[arg(long)]
        approve: String,
    },
    /// Stop extra suggestions, preserving approved work and the default allowance.
    Stop {
        project: String,
        #[arg(long)]
        revision: String,
    },
}

impl Maintenance {
    pub(super) fn request(self) -> Value {
        match self {
            Self::Status { project } => json!({"op":"maintenance_status","project":project}),
            Self::Inspect(limits) => limits.request(None),
            Self::Enable { limits, approve } => limits.request(Some(approve)),
            Self::Stop { project, revision } => {
                json!({"op":"stop_renewals","project":project,"revision":revision})
            }
        }
    }
}
