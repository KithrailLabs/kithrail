//! Private local-only scheduler exchange. No API key, wallet key, arbitrary
//! model prompt or filesystem location is accepted by the daemon.
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use kithrail_protocol::rpc;
pub(super) use kithrail_runtime::farm_files::private_input;
use kithrail_runtime::farm_files::{poll, read_permit};
use kithrail_runtime::{FarmBinding, FarmChoice, FarmRequest};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

mod accepted;

#[derive(Subcommand)]
pub(super) enum Action {
    /// Inspect local leases and persistent holds. Does not contact a network.
    Status,
    /// Emit a bounded hardware sample without project, agent or wallet data.
    Health,
    /// Preview a scoped scheduler pin, optionally with its own private
    /// daemon inbox. Review the terms before repeating with --approve.
    Pin {
        #[arg(long)]
        project: String,
        #[arg(long)]
        signer: String,
        #[arg(long,value_parser=["personal","volunteer","reward","funded"])]
        mode: String,
        #[arg(long, default_value_t = 1)]
        hours: u16,
        #[arg(long)]
        watch: bool,
        #[arg(long)]
        approve: Option<String>,
    },
    /// Show this device's active, supervised local scheduler folder.
    Inbox {
        #[arg(long)]
        project: String,
    },
    /// Pin a public scheduler key temporarily. Does not enable contribution.
    Authorize {
        #[arg(long)]
        project: String,
        #[arg(long)]
        signer: String,
        #[arg(long,value_parser=["personal","volunteer","reward","funded"])]
        mode: String,
        #[arg(long, default_value_t = 1)]
        hours: u16,
    },
    /// End the project's leases and remove its scheduler authority.
    Revoke {
        #[arg(long)]
        project: String,
    },
    /// Authorize no work. Export a scoped request for an already eligible worker.
    Inspect {
        #[arg(long)]
        project: String,
        #[arg(long)]
        objective: String,
        #[arg(long)]
        agent: String,
        #[arg(long,value_parser=["implement","review"])]
        kind: String,
        #[arg(long,value_parser=["personal","volunteer","reward","funded"])]
        mode: String,
        #[arg(long)]
        output: Option<PathBuf>,
        /// Save a private, signed local payment binding. Contains a wallet
        /// address and project identifiers. Only for reward or funded work.
        #[arg(long, value_name = "FILE")]
        binding: Option<PathBuf>,
        /// Bind this reward implementation to the current independently
        /// reviewed project roster, objective and policy in a private file.
        #[arg(long, value_name = "FILE", requires = "binding")]
        objective_witness: Option<PathBuf>,
        /// Use a separately agreed delivery procedure for project-only funding.
        /// Skips the single-task and independent roster preflight.
        #[arg(long, requires = "binding", conflicts_with = "objective_witness")]
        separate_acceptance: bool,
    },
    /// Save a fresh, private device confirmation of an active funded lease.
    /// A zero wait samples once. No lease, payment or work is authorized.
    Accepted {
        #[arg(long, value_name = "FILE")]
        inspect: PathBuf,
        #[arg(long, value_name = "FILE")]
        output: PathBuf,
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u16).range(0..=3600))]
        wait_seconds: u16,
    },
    /// Submit a signed local permit and condition this objective on future permits.
    Submit {
        #[arg(long)]
        permit: PathBuf,
    },
    /// Cancel just this local permit, retaining a hold on the objective.
    Stop {
        #[arg(long)]
        id: String,
    },
    /// Hold local provider work before a paid permit. Preview first, then
    /// repeat with --approve. No payment or scheduler is authorized.
    Hold {
        #[arg(long)]
        project: String,
        #[arg(long)]
        objective: String,
        /// Current objective revision in this project's status.
        #[arg(long, value_parser=clap::value_parser!(u32).range(1..))]
        revision: u32,
        #[arg(long,value_parser=["reward","funded"])]
        mode: String,
        #[arg(long)]
        approve: Option<String>,
    },
    /// Preview a shared task plan for an objective on hold. Applying
    /// it requires --approve and leaves this computer's payment hold intact.
    PlanHeld {
        #[arg(long)]
        project: String,
        #[arg(long)]
        objective: String,
        /// Current stopped hold revision from farm status.
        #[arg(long)]
        expected: String,
        /// Digest from this exact preview. Peers may act on the shared tasks.
        #[arg(long)]
        approve: Option<String>,
    },
    /// Explicitly remove the payment condition. Ordinary rules then apply.
    Release {
        #[arg(long)]
        project: String,
        #[arg(long)]
        objective: String,
        /// Exact stopped hold revision shown by farm status on this device.
        #[arg(long)]
        expected: String,
        #[arg(long, required = true)]
        acknowledge_unpaid: bool,
    },
    /// Watch an owner-only inbox for signed requests and cancellations.
    /// Replaces health.json, consumes recognized files and never grants access.
    Watch {
        #[arg(long)]
        inbox: PathBuf,
        #[arg(long)]
        once: bool,
    },
}

fn send(home: &Path, request: FarmRequest) -> Result<Value> {
    rpc(home, &json!({"op":"farm","request":request}))
}

fn delivery_preflight(mode: &str, binding: bool, separate_acceptance: bool) -> Result<bool> {
    let funded_binding = mode == "funded" && binding;
    ensure!(
        !separate_acceptance || funded_binding,
        "--separate-acceptance requires --mode funded and --binding"
    );
    Ok(funded_binding && !separate_acceptance)
}

impl Action {
    pub(super) fn execute(self, home: &Path) -> Result<Value> {
        use FarmRequest as R;
        let request = match self {
            Self::Status => R::Status,
            Self::Health => R::Health,
            Self::Pin {
                project,
                signer,
                hours,
                mode,
                watch,
                approve,
            } => R::Pin {
                choice: FarmChoice {
                    project,
                    signer,
                    hours,
                    watch,
                    mode: serde_json::from_value(Value::String(mode))?,
                },
                approval: approve,
            },
            Self::Inbox { project } => {
                let status = send(home, R::Status)?;
                let grant = status["grants"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|row| row["project"] == project))
                    .context("No active scheduler for this project")?;
                let folder = grant["inbox"]["folder"]
                    .as_str()
                    .filter(|name| {
                        name.strip_prefix("farm-inbox-")
                            .is_some_and(kithrail_core::valid_hash)
                    })
                    .context("No supervised inbox for this scheduler")?;
                return Ok(
                    json!({"project":project,"inbox":home.join(folder),"expires_at":grant["expires_at"],
                    "progress":grant["inbox"]}),
                );
            }
            Self::Authorize {
                project,
                signer,
                hours,
                mode,
            } => R::Authorize {
                project,
                signer,
                hours,
                mode: serde_json::from_value(Value::String(mode))?,
            },
            Self::Revoke { project } => R::Revoke { project },
            Self::Inspect {
                project,
                objective,
                agent,
                kind,
                output,
                mode,
                binding,
                objective_witness,
                separate_acceptance,
            } => {
                let guided_delivery =
                    delivery_preflight(&mode, binding.is_some(), separate_acceptance)?;
                if let Some(path) = &objective_witness {
                    ensure!(
                        mode == "reward" && kind == "implement" && binding.is_some(),
                        "an objective witness requires --binding, --mode reward and --kind implement"
                    );
                    ensure!(
                        !path.try_exists()?
                            && binding.as_ref() != Some(path)
                            && output.as_ref() != Some(path),
                        "choose a separate new private file for the objective witness"
                    );
                }
                if let Some(path) = &binding {
                    ensure!(
                        !path.try_exists()? && output.as_ref() != Some(path),
                        "choose separate new private files for the assignment and payment binding"
                    );
                }
                if let Some(path) = &output {
                    ensure!(!path.try_exists()?, "choose a new inspection file");
                }
                let kind = serde_json::from_value(Value::String(kind))?;
                let mode = serde_json::from_value(Value::String(mode))?;
                let request = R::Inspect {
                    project,
                    objective,
                    agent,
                    kind,
                    mode,
                    binding: binding.is_some(),
                    objective_witness: objective_witness.is_some(),
                    guided_delivery,
                };
                let reply = rpc(home, &json!({"op":"farm","request": &request}))?;
                let reply = if let Some(path) = binding {
                    let device = rpc(home, &json!({"op":"identity"}))?;
                    let record: FarmBinding = serde_json::from_value(reply)?;
                    let export = record.checked_export(
                        device["id"].as_str().context("local device unavailable")?,
                        &request,
                    )?;
                    if let Some(file) = objective_witness {
                        let proof = export
                            .objective_witness
                            .context("objective witness not returned")?;
                        kithrail_store::save_private(&file, proof.as_slice())?;
                    }
                    kithrail_store::save_private(&path, export.binding.as_slice())?;
                    export.inspect
                } else {
                    reply
                };
                if let Some(output) = output {
                    let bytes = kithrail_store::save_private(
                        &output,
                        serde_json::to_vec(&reply)?.as_slice(),
                    )?;
                    return Ok(json!({"output":output,"bytes":bytes}));
                }
                return Ok(reply);
            }
            Self::Accepted {
                inspect,
                output,
                wait_seconds,
            } => return accepted::run(home, &inspect, &output, wait_seconds),
            Self::Submit { permit } => R::Submit {
                permit: Box::new(read_permit(&permit)?),
            },
            Self::Stop { id } => R::Stop { id },
            Self::Hold {
                project,
                objective,
                revision,
                mode,
                approve,
            } => R::HoldObjective {
                project,
                objective,
                revision,
                mode: serde_json::from_value(Value::String(mode))?,
                approval: approve,
            },
            Self::PlanHeld {
                project,
                objective,
                expected,
                approve,
            } => R::PlanHeld {
                project,
                objective,
                expected,
                approval: approve,
            },
            Self::Release {
                project,
                objective,
                expected,
                acknowledge_unpaid,
            } => R::Release {
                project,
                objective,
                expected,
                acknowledge_unpaid,
            },
            Self::Watch { inbox, once } => loop {
                let result = poll(&inbox, &mut |r| send(home, r))?;
                if once {
                    return Ok(result);
                }
                if result["rejected"] != 0 {
                    eprintln!(
                        "One or more private scheduler requests were rejected. Inspect farm status."
                    );
                }
                std::thread::sleep(Duration::from_secs(1));
            },
        };
        send(home, request)
    }
}

#[test]
fn funded_bindings_default_to_guided_delivery() {
    use clap::Parser;
    #[derive(Parser)]
    struct Input {
        #[command(subcommand)]
        action: Action,
    }
    let mut args = vec![
        "farm",
        "inspect",
        "--project",
        "p",
        "--objective",
        "o",
        "--agent",
        "a",
        "--kind",
        "review",
        "--mode",
        "funded",
    ];
    let guided = |args: &[&str]| -> Result<bool> {
        let Action::Inspect {
            mode,
            binding,
            separate_acceptance,
            ..
        } = Input::try_parse_from(args)?.action
        else {
            unreachable!()
        };
        delivery_preflight(&mode, binding.is_some(), separate_acceptance)
    };
    assert!(!guided(&args).unwrap());
    args.push("--separate-acceptance");
    assert!(guided(&args).is_err());
    args.pop();
    args.extend(["--binding", "binding.json"]);
    assert!(guided(&args).unwrap());
    args.push("--separate-acceptance");
    assert!(!guided(&args).unwrap());
    for mode in ["reward", "volunteer", "personal"] {
        args[11] = mode;
        assert!(guided(&args).is_err());
        assert!(!guided(&args[..args.len() - 1]).unwrap());
    }
}

#[test]
fn hold_requires_a_current_revision_and_explicit_paid_terms() {
    use clap::Parser;
    #[derive(Parser)]
    struct Input {
        #[command(subcommand)]
        action: Action,
    }
    let mut args = vec!["farm", "hold", "--project", "p", "--objective", "o"];
    assert!(Input::try_parse_from(&args).is_err());
    args.extend(["--revision", "2", "--mode"]);
    for mode in ["personal", "volunteer", ""] {
        args.push(mode);
        assert!(Input::try_parse_from(&args).is_err());
        args.pop();
    }
    args.push("reward");
    assert!(matches!(
        Input::try_parse_from(&args).unwrap().action,
        Action::Hold {
            approve: None,
            revision: 2,
            ..
        }
    ));
    args.pop();
    args.extend(["funded", "--approve", "token"]);
    assert!(matches!(Input::try_parse_from(&args).unwrap().action,
        Action::Hold { approve: Some(a), mode, .. } if a=="token" && mode=="funded"));
    args[7] = "0";
    assert!(Input::try_parse_from(&args).is_err());
}

#[test]
fn release_requires_reviewed_revision_and_explicit_unpaid_acknowledgement() {
    use clap::Parser;
    #[derive(Parser)]
    struct Input {
        #[command(subcommand)]
        action: Action,
    }
    let mut args = vec!["farm", "release", "--project", "p", "--objective", "o"];
    assert!(Input::try_parse_from(&args).is_err());
    args.push("--acknowledge-unpaid");
    assert!(Input::try_parse_from(&args).is_err());
    args.pop();
    let revision = "a".repeat(64);
    args.extend(["--expected", &revision]);
    assert!(Input::try_parse_from(&args).is_err());
    args.push("--acknowledge-unpaid");
    assert!(matches!(
        Input::try_parse_from(&args).unwrap().action,
        Action::Release{expected,acknowledge_unpaid:true,..} if expected==revision
    ));
}

#[test]
fn plan_held_never_releases_or_accepts_task_input() {
    use clap::Parser;
    #[derive(Parser)]
    struct Input {
        #[command(subcommand)]
        action: Action,
    }
    let mut args = vec!["farm", "plan-held", "--project", "p", "--objective", "o"];
    assert!(Input::try_parse_from(&args).is_err());
    args.extend(["--expected", "revision"]);
    assert!(matches!(
        Input::try_parse_from(&args).unwrap().action,
        Action::PlanHeld { approve: None, .. }
    ));
    for flag in ["--acknowledge-unpaid", "--tasks"] {
        args.push(flag);
        assert!(Input::try_parse_from(&args).is_err());
        args.pop();
    }
    args.extend(["--approve", "digest"]);
    assert!(matches!(Input::try_parse_from(&args).unwrap().action,
        Action::PlanHeld{approve:Some(id),..} if id=="digest"));
}
