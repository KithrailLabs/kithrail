//! Read or edit local admission limits without changing grants or billing.
use super::*;
use kithrail_inference::Contribution;

#[derive(clap::Args)]
pub(super) struct Concurrency {
    /// Maximum jobs on this computer, including validation without a provider.
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=16))]
    total: Option<u8>,
    /// Maximum active Codex agents across projects. Zero lets existing jobs finish and blocks new ones.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=16))]
    codex: Option<u8>,
    /// Maximum active Claude agents across accounts and projects. Zero pauses new jobs.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=16))]
    claude: Option<u8>,
    /// Maximum active Cursor agents across accounts and projects. Zero pauses new jobs.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=16))]
    cursor: Option<u8>,
    /// Maximum local agents, subject to available memory and other device limits.
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=16))]
    local: Option<u8>,
    /// Maximum starts of missing local model tests per rolling 24 hours. Zero disables them.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=24))]
    idle_benchmarks: Option<u8>,
}

impl Concurrency {
    pub(super) fn run(self, dir: &Path) -> Result<Value> {
        let status = rpc(dir, &json!({"op":"status"}))?;
        ensure!(
            status["contribution"]["provider_slots"].is_object()
                && status["limits_hash"].is_string(),
            "update the running daemon to manage provider limits"
        );
        let mut rules: Contribution = serde_json::from_value(status["contribution"].clone())?;
        let original = rules.clone();
        let supported = status["contribution"]["idle_benchmarks"].is_u64();
        ensure!(
            supported || self.idle_benchmarks.is_none(),
            "update the running daemon to enable idle benchmarks"
        );
        let slots = &mut rules.provider_slots;
        for (target, requested) in [
            (&mut rules.slots, self.total),
            (&mut slots.codex, self.codex),
            (&mut slots.claude, self.claude),
            (&mut slots.cursor, self.cursor),
            (&mut slots.local, self.local),
            (&mut rules.idle_benchmarks, self.idle_benchmarks),
        ] {
            if let Some(limit) = requested {
                *target = limit;
            }
        }
        if rules != original {
            rules.check()?;
            let mut settings = serde_json::to_value(&rules)?;
            if !supported {
                settings.as_object_mut().unwrap().remove("idle_benchmarks");
            }
            rpc(
                dir,
                &json!({"op":"contribute","settings":settings,"expected":status["limits_hash"]}),
            )?;
        }
        let mut result = json!({"total":rules.slots,"provider_slots":rules.provider_slots});
        if supported {
            result["idle_benchmarks"] = json!(rules.idle_benchmarks);
            result["starts_in_last_day"] = status["idle_test_status"]["starts"].clone();
        }
        Ok(result)
    }
}
