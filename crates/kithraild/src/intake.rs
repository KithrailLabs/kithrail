//! Public repository reads and optional reviewer suggestions share the
//! same scope preview. Enabling requires the exact inspected configuration.
use super::*;

#[derive(clap::Args)]
pub(super) struct Scope {
    project: String,
    /// Project repository name, for example "kithrail". Omit for reviews alone.
    #[arg(long)]
    repository: Option<String>,
    /// Hold each new issue on this publisher until matching payment terms are authorized.
    #[arg(long, requires = "repository", value_parser = ["reward", "funded"])]
    hold: Option<String>,
    /// "labelled" requires the kithrail label. "open" admits public submissions.
    #[arg(long, value_parser = ["labelled", "collaborators", "open"], default_value = "labelled")]
    selection: String,
    /// Consider one optional, testable improvement per accepted change.
    #[arg(long)]
    follow_ups: bool,
    /// Maximum simultaneous objectives from each source.
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(1..=8))]
    limit: u8,
}

impl Scope {
    fn request(self, approval: Option<String>) -> Value {
        let mut message = json!({
            "op":"inspect_intake","project":self.project,
            "request":{"repository":self.repository,"selection":self.selection,
                "limit":self.limit,"follow_ups":self.follow_ups}
        });
        if let Some(mode) = self.hold {
            message["request"]["issue_hold"] = json!(mode);
        }
        if let Some(approval) = approval {
            message["op"] = json!("enable_intake");
            message["approval"] = json!(approval);
        }
        message
    }
}

#[derive(Subcommand)]
pub(super) enum Intake {
    /// Check the scope, public source and first page without starting work.
    Inspect(Scope),
    /// Repeat the inspected options with their approval ID.
    Enable {
        #[command(flatten)]
        scope: Scope,
        #[arg(long)]
        approval: String,
    },
    /// Examine the current source, poll result, holds and queue sizes.
    Status { project: String },
    /// Check now, respecting project and account limits.
    Check { project: String },
    /// Retire a specific imported request, keeping its history and skipping re-import.
    Dismiss {
        project: String,
        objective: String,
        #[arg(long)]
        revision: u32,
    },
    /// Stop bringing in work. Existing objectives retain their history.
    Disable {
        project: String,
        #[arg(long)]
        revision: String,
    },
}

impl Intake {
    pub(super) fn request(self) -> Value {
        match self {
            Self::Inspect(scope) => scope.request(None),
            Self::Enable { scope, approval } => scope.request(Some(approval)),
            Self::Status { project } => json!({"op":"intake_status","project":project}),
            Self::Check { project } => json!({"op":"check_intake","project":project}),
            Self::Dismiss {
                project,
                objective,
                revision,
            } => {
                json!({"op":"dismiss_intake","project":project,"objective":objective,"revision":revision})
            }
            Self::Disable { project, revision } => {
                json!({"op":"disable_intake","project":project,"revision":revision})
            }
        }
    }
}

#[test]
fn payment_terms_require_an_issue_source_and_apply_to_both_steps() {
    use clap::Parser;
    #[derive(Parser)]
    struct Test {
        #[command(subcommand)]
        intake: Intake,
    }
    let parse = |args: &[&str]| Test::try_parse_from(args.iter().copied());
    let ordinary = parse(&["cli", "inspect", "project", "--follow-ups"]).unwrap();
    assert!(
        ordinary.intake.request()["request"]
            .get("issue_hold")
            .is_none()
    );
    assert!(parse(&["cli", "inspect", "project", "--hold", "reward"]).is_err());
    for mode in ["personal", "volunteer", "funded", "reward"] {
        let mut args = vec![
            "cli",
            "inspect",
            "project",
            "--repository",
            "repo",
            "--hold",
            mode,
        ];
        if matches!(mode, "personal" | "volunteer") {
            assert!(parse(&args).is_err());
            continue;
        }
        let inspect = parse(&args).unwrap().intake.request();
        args[1] = "enable";
        args.extend(["--approval", "confirmed"]);
        let enable = parse(&args).unwrap().intake.request();
        assert_eq!(inspect["request"]["issue_hold"], mode);
        assert_eq!(inspect["request"], enable["request"]);
        assert_eq!(enable["approval"], "confirmed");
    }
}
