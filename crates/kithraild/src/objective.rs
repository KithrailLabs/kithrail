//! Both the CLI and the dashboard pin numeric goals to a reviewed project.
use super::*;

#[derive(clap::Args)]
pub(super) struct Objective {
    project: String,
    title: String,
    /// Preview a shared objective with a local payment hold. No work starts here
    /// until a matching permit. Other computers keep their own permissions.
    #[arg(long, value_parser = ["reward", "funded"])]
    hold: Option<String>,
    /// Confirm the exact --hold preview within two minutes.
    #[arg(long, requires = "hold")]
    approve: Option<String>,
    /// Do not offer a further attempt for a newly staged, unfinished edit.
    #[arg(long)]
    no_continuation: bool,
    /// An existing nonvisual project check that prints one decimal number.
    #[arg(long, requires = "bound")]
    goal_check: Option<String>,
    /// Maximum acceptable output, inclusive.
    #[arg(
        long,
        group = "bound",
        requires = "goal_check",
        allow_negative_numbers = true
    )]
    at_most: Option<String>,
    /// Minimum acceptable output, inclusive.
    #[arg(
        long,
        group = "bound",
        requires = "goal_check",
        allow_negative_numbers = true
    )]
    at_least: Option<String>,
}

impl Objective {
    pub(super) fn request(self, dir: &Path) -> Result<Value> {
        let wrap = |mut draft: Value| {
            if let Some(mode) = &self.hold {
                draft["mode"] = json!(mode);
                json!({"op":"farm","request":{"action":"create_held","draft":draft,"approval":self.approve}})
            } else {
                draft["op"] = json!("objective");
                draft
            }
        };
        let mut cmd = json!({"project":self.project,"title":self.title,
            "priority":Priority::Directed});
        if self.no_continuation && self.goal_check.is_none() {
            return Ok(wrap(cmd));
        }
        let status = rpc(dir, &json!({"op":"status","project":self.project}))?;
        let repos = status["view"]["spec"]["repos"]
            .as_array()
            .context("project unavailable")?;
        if repos.is_empty() {
            ensure!(
                self.goal_check.is_none(),
                "a metric requires a project with repository checks"
            );
            return Ok(wrap(cmd));
        }
        ensure!(
            status["goal_status"].is_object() && status["spec_hash"].is_string(),
            "upgrade the running daemon to use persistent objectives"
        );
        let target = self.goal_check.map(|check| {
            let (comparison, value) = if let Some(max) = self.at_most {
                ("at_most", Some(max))
            } else {
                ("at_least", self.at_least)
            };
            json!({"check":check,"comparison":comparison,"value":value})
        });
        cmd["goal"] = json!({"persistent":!self.no_continuation,
            "expected":status["spec_hash"],"target":target});
        Ok(wrap(cmd))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_goal_requires_one_existing_check_and_one_bound() {
        use clap::Parser;
        #[derive(Parser)]
        struct Test {
            #[command(flatten)]
            goal: Objective,
        }
        let parse = |flags: &[&str]| {
            Test::try_parse_from(
                ["cli", "project", "outcome"]
                    .iter()
                    .chain(flags.iter())
                    .copied(),
            )
        };
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--no-continuation"]).is_ok());
        assert!(parse(&["--approve", "ticket"]).is_err());
        assert!(parse(&["--hold", "personal"]).is_err());
        let request = |flags: &[&str]| parse(flags).unwrap().goal.request(Path::new(".")).unwrap();
        let regular = request(&["--no-continuation"]);
        assert_eq!(
            regular,
            json!({"op":"objective","project":"project","title":"outcome","priority":"directed"})
        );
        let preview = request(&["--no-continuation", "--hold", "reward"]);
        assert_eq!(
            preview,
            json!({"op":"farm","request":{"action":"create_held",
            "draft":{"project":"project","title":"outcome","priority":"directed","mode":"reward"},
            "approval":null}})
        );
        let approved = request(&[
            "--no-continuation",
            "--hold",
            "funded",
            "--approve",
            "ticket",
        ]);
        assert_eq!(approved["request"]["draft"]["mode"], "funded");
        assert_eq!(approved["request"]["approval"], "ticket");
        assert!(parse(&["--goal-check", "p95", "--at-most", "45.5"]).is_ok());
        assert!(parse(&["--goal-check", "delta", "--at-least", "-0.2"]).is_ok());
        assert!(parse(&["--goal-check", "p95"]).is_err());
        assert!(parse(&["--at-least", "80"]).is_err());
        assert!(parse(&["--goal-check", "p95", "--at-most", "90", "--at-least", "50"]).is_err());
    }
}
