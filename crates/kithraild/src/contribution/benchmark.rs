//! No shell commands, model URLs or user prompts cross the boundary. This
//! client verifies signed observations before writing them to private files.
use super::*;
use crate::farm::private_input;
use kithrail_inference::ollama::hub::Pin;
use kithrail_runtime::{BenchmarkAction, BenchmarkMode, BenchmarkObservation, BenchmarkRequest};

#[derive(Subcommand)]
pub(crate) enum Operation {
    /// Query public metadata for an approved model and save a pin. No weights are fetched.
    Inspect {
        #[arg(long)]
        project: String,
        #[arg(long)]
        repository: String,
        #[arg(long, value_parser = ["plan","review","classify","implement","assist","geometry"])]
        skill: String,
        /// Deterministic selection among the available compatible GGUF files.
        #[arg(long, default_value_t = 0)]
        variant: u8,
        #[arg(long)]
        output: PathBuf,
    },
    /// List known comparison targets, optionally save a single pinned citation.
    Targets {
        #[arg(long)]
        project: String,
        #[arg(long, requires = "output")]
        target: Option<String>,
        #[arg(long, requires = "target")]
        output: Option<PathBuf>,
    },
    /// Inspect the exact offer, then approve once with its short-lived preview.
    Authorize {
        #[arg(long)]
        project: String,
        #[arg(long)]
        objective: String,
        #[arg(long)]
        request: PathBuf,
        #[arg(long)]
        pin: PathBuf,
        #[arg(long, value_parser = ["volunteer", "reward"])]
        mode: String,
        #[arg(long)]
        approve: Option<String>,
    },
    /// Inspect the current local authorization and readiness for export.
    Status {
        #[arg(long)]
        project: String,
    },
    /// Cancel pending work and further exports while preserving trial history.
    Cancel {
        #[arg(long)]
        project: String,
        #[arg(long)]
        challenge: String,
    },
    /// Export the local result for this request only. Contains operator metadata.
    Export {
        #[arg(long)]
        project: String,
        #[arg(long)]
        challenge: String,
        #[arg(long)]
        acknowledge_private: bool,
        #[arg(long)]
        output: PathBuf,
    },
}

fn call(dir: &Path, request: BenchmarkAction) -> Result<Value> {
    rpc(dir, &json!({"op":"benchmark","request":request}))
}

impl Operation {
    pub(super) fn execute(self, dir: &Path) -> Result<Value> {
        let action = match self {
            Self::Inspect {
                project,
                repository,
                skill,
                variant,
                output,
            } => {
                let item = rpc(
                    dir,
                    &json!({"op":"inspect_benchmark","project":project,
                    "repository":repository,"skill":skill,"variant":variant}),
                )?;
                let pin: Pin = serde_json::from_value(item["pin"].clone())?;
                pin.check()?;
                ensure!(
                    pin.repository == repository
                        && item["key"]["skill"] == skill
                        && item["key"]["weights"] == pin.sha256
                        && item["key"]["manifest"] == pin.manifest_sha256,
                    "unexpected model citation"
                );
                save(&output, &pin)?;
                return Ok(item);
            }
            Self::Targets {
                project,
                target,
                output,
            } => {
                let list = call(dir, BenchmarkAction::Targets { project })?;
                if let (Some(id), Some(path)) = (target, output) {
                    let item = list["targets"]
                        .as_array()
                        .context("invalid target list")?
                        .iter()
                        .find(|item| item["id"] == id)
                        .context("target unavailable")?;
                    ensure!(item["held"] == false, "target on hold");
                    let pin: Pin = serde_json::from_value(item["pin"].clone())?;
                    pin.check()?;
                    save(&path, &pin)?;
                    return Ok(json!({"id":id,"key":item["key"],"licenses":item["licenses"]}));
                }
                return Ok(list);
            }
            Self::Authorize {
                project,
                objective,
                request,
                pin,
                mode,
                approve,
            } => {
                let request: BenchmarkRequest =
                    serde_json::from_slice(&private_input(&request, 4096)?)
                        .map_err(|_| anyhow::anyhow!("invalid study request"))?;
                let pin: Pin = serde_json::from_slice(&private_input(&pin, 4096)?)
                    .map_err(|_| anyhow::anyhow!("invalid pinned model citation"))?;
                pin.check()?;
                let mode: BenchmarkMode = serde_json::from_value(json!(mode))?;
                BenchmarkAction::Authorize {
                    project,
                    objective,
                    request: Box::new(request),
                    pin: Box::new(pin),
                    mode,
                    approve,
                }
            }
            Self::Status { project } => BenchmarkAction::Status { project },
            Self::Cancel { project, challenge } => BenchmarkAction::Cancel { project, challenge },
            Self::Export {
                project,
                challenge,
                acknowledge_private,
                output,
            } => {
                ensure!(
                    acknowledge_private,
                    "acknowledge the private operator and benchmark metadata first"
                );
                let signed: Signed<BenchmarkObservation> = serde_json::from_value(call(
                    dir,
                    BenchmarkAction::Export {
                        project,
                        challenge: challenge.clone(),
                        acknowledge_private,
                    },
                )?)?;
                let reply = BenchmarkObservation::summary(&signed, &challenge)?;
                save(&output, &signed)?;
                return Ok(reply);
            }
        };
        call(dir, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Command {
        #[command(subcommand)]
        operation: Operation,
    }

    #[test]
    fn no_inferred_payment_mode_or_private_export() {
        let mut args = vec![
            "test",
            "authorize",
            "--project",
            "p",
            "--objective",
            "o",
            "--request",
            "request.json",
            "--pin",
            "pin.json",
        ];
        assert!(Command::try_parse_from(&args).is_err());
        args.extend(["--mode", "automatic"]);
        assert!(Command::try_parse_from(&args).is_err());
        args.pop();
        for mode in ["reward", "volunteer"] {
            args.push(mode);
            assert!(Command::try_parse_from(&args).is_ok());
            args.pop();
        }
        let operation = Command::try_parse_from([
            "test",
            "export",
            "--project",
            "p",
            "--challenge",
            "h",
            "--output",
            "result.json",
        ])
        .unwrap()
        .operation;
        let error = operation.execute(Path::new("unused")).unwrap_err();
        assert!(error.to_string().contains("acknowledge"));
    }
}
