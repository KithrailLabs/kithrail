//! Local owner commands. No policy or download authority crosses the network.
use clap::Subcommand;
use kithrail_runtime::TrialPolicy;
use serde_json::{Value, json};

#[derive(Subcommand)]
pub(super) enum Action {
    /// Inspect consent, cumulative download reservations, results and signed project reports.
    Show { project: String },
    /// Ask a set of trusted operators to retest a signed comparison. Never grants compute.
    Request {
        project: String,
        object: String,
        #[arg(long, required = true)]
        evaluator: Vec<String>,
        /// Current panel event, required when replacing a prior request.
        #[arg(long)]
        previous: Option<String>,
    },
    /// Withdraw your own report without erasing the historical verdict.
    Withdraw {
        project: String,
        object: String,
        reason: String,
    },
    /// Resolve a withdrawn warning using two new independent matching trials.
    Resolve {
        project: String,
        object: String,
        withdrawal: String,
        reason: String,
        #[arg(long, required = true)]
        evidence: Vec<String>,
    },
    /// Inspect the original notices for one retained model on this computer.
    Terms { model: String },
    /// Stop new trials for this project. Existing assignments and reservations remain.
    Disable {
        project: String,
        #[arg(long)]
        expected: String,
    },
    /// Replace this project's local discovery preferences. Omitted optional permissions stay off.
    Set {
        project: String,
        /// Revision from model-trials show for this project and computer.
        #[arg(long)]
        expected: String,
        /// Exact public Hugging Face publisher name. Repeat for up to six.
        #[arg(long, required = true)]
        publisher: Vec<String>,
        /// Cumulative weight download ceiling including all prior reservations.
        #[arg(long,value_parser=clap::value_parser!(u32).range(64..=65536))]
        budget_mib: u32,
        /// Maximum size of a single set of weights.
        #[arg(long,value_parser=clap::value_parser!(u32).range(64..=16384))]
        max_file_mib: u32,
        /// Stop once this many new models have been retained.
        #[arg(long,value_parser=clap::value_parser!(u8).range(1..=8))]
        keep: u8,
        /// Permit an occasional new-release trial when no gap has been measured.
        #[arg(long)]
        explore: bool,
        /// Permit an independent test of a trusted project peer's recommendation.
        #[arg(long)]
        try_reports: bool,
        /// Publish signed synthetic comparison results to the project's history.
        #[arg(long)]
        share_reports: bool,
        /// Give improved models ordinary local access to this project.
        #[arg(long)]
        auto_connect: bool,
    },
}

impl Action {
    pub(super) fn request(self) -> Value {
        match self {
            Self::Show { project } => json!({"op":"model_trials","project":project}),
            Self::Request {
                project,
                object,
                evaluator,
                previous,
            } => json!({"op":"change_trial","project":project,
                "change":{"action":"request","object":object,"evaluators":evaluator,"previous":previous}}),
            Self::Withdraw {
                project,
                object,
                reason,
            } => json!({"op":"change_trial","project":project,
                "change":{"action":"withdraw","object":object,"reason":reason}}),
            Self::Resolve {
                project,
                object,
                withdrawal,
                reason,
                evidence,
            } => json!({"op":"change_trial","project":project,
                "change":{"action":"resolve","object":object,"withdrawal":withdrawal,"reason":reason,"evidence":evidence}}),
            Self::Terms { model } => json!({"op":"trial_terms","model":model}),
            Self::Disable { project, expected } => {
                json!({"op":"set_model_trials","project":project,"expected":expected,"policy":null})
            }
            Self::Set {
                project,
                expected,
                publisher,
                budget_mib,
                max_file_mib,
                keep,
                explore,
                try_reports,
                share_reports,
                auto_connect,
            } => {
                let policy = TrialPolicy {
                    publishers: publisher.into_iter().collect(),
                    budget_mib,
                    max_file_mib,
                    keep,
                    explore,
                    try_reports,
                    share_reports,
                    auto_connect,
                };
                json!({"op":"set_model_trials","project":project,"expected":expected,"policy":policy})
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;
    #[derive(Parser)]
    struct Args {
        #[command(subcommand)]
        action: Action,
    }
    #[test]
    fn every_optional_grant_is_independent_and_off_by_default() {
        let mut args = vec![
            "test",
            "set",
            "project",
            "--expected",
            "revision",
            "--publisher",
            "Example",
            "--budget-mib",
            "1024",
            "--max-file-mib",
            "768",
            "--keep",
            "1",
        ];
        let plain = Args::try_parse_from(&args).unwrap().action.request();
        for field in ["share_reports", "explore", "try_reports", "auto_connect"] {
            assert_eq!(plain["policy"][field], false);
        }
        args.extend(["--try-reports", "--explore"]);
        let extended = Args::try_parse_from(&args).unwrap().action.request();
        assert_eq!(extended["policy"]["try_reports"], true);
        assert_eq!(extended["policy"]["explore"], true);
        assert_eq!(extended["policy"]["share_reports"], false);
        assert_eq!(extended["policy"]["auto_connect"], false);
        args[12] = "9";
        assert!(Args::try_parse_from(&args).is_err());
    }
}
