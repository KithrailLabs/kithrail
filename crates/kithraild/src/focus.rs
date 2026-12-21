use super::*;

#[derive(Subcommand)]
pub(super) enum Focus {
    /// See project IDs, queue coverage, current preferences and the last allocation.
    Show,
    /// Balance eligible projects by weighted demand and active agents.
    Dynamic {
        /// Revision returned by focus show.
        #[arg(long)]
        expected: String,
    },
    /// Divide new starts among the listed projects. Omitted projects receive zero.
    Weighted {
        #[arg(long)]
        expected: String,
        /// Repeat PROJECT=WEIGHT with a relative weight between 0 and 100.
        #[arg(long, value_name = "PROJECT=WEIGHT", required = true)]
        share: Vec<String>,
    },
    /// Limit automatic starts to one project, even when its queue empties.
    Full {
        project: String,
        #[arg(long)]
        expected: String,
    },
    /// Change work weights (1–100) or decide which work always goes first.
    Mix {
        #[arg(long)]
        expected: String,
        /// 'directed' puts critical first, then human requests. 'mixed' weighs all five.
        #[arg(long,value_parser=["critical","directed","mixed"])]
        first: Option<String>,
        #[arg(long)]
        critical: Option<u16>,
        #[arg(long)]
        directed: Option<u16>,
        #[arg(long)]
        dependency: Option<u16>,
        #[arg(long)]
        improvement: Option<u16>,
        #[arg(long)]
        evolution: Option<u16>,
    },
}

fn split(entries: Vec<String>) -> Result<Value> {
    let mut weights = std::collections::BTreeMap::new();
    for entry in entries {
        let (project, raw) = entry
            .split_once('=')
            .context("Use --share PROJECT=WEIGHT")?;
        let weight = raw
            .parse::<u16>()
            .context("Use a whole project weight between 0 and 100")?;
        ensure!(
            !project.is_empty() && weight <= 100,
            "Use --share PROJECT=WEIGHT with a weight between 0 and 100"
        );
        ensure!(
            weights.insert(project.to_owned(), weight).is_none(),
            "List each project once"
        );
    }
    ensure!(
        weights.values().any(|&n| n > 0),
        "Give at least one project a positive weight"
    );
    Ok(json!({"mode":"weighted","shares":weights}))
}

impl Focus {
    pub fn request(self, dir: &Path) -> Result<Value> {
        let show = json!({"op":"project_focus"});
        if matches!(self, Self::Show) {
            return Ok(show);
        }
        let current = rpc(dir, &show)?;
        let mut policy = current
            .get("policy")
            .context("This daemon does not support project focus")?
            .clone();
        let expected = match self {
            Self::Show => unreachable!(),
            Self::Dynamic { expected } => {
                policy["projects"] = json!({"mode":"dynamic"});
                expected
            }
            Self::Full { project, expected } => {
                policy["projects"] = json!({"mode":"full","project":project});
                expected
            }
            Self::Weighted { share, expected } => {
                policy["projects"] = split(share)?;
                expected
            }
            Self::Mix {
                expected,
                first,
                critical,
                directed,
                dependency,
                improvement,
                evolution,
            } => {
                let before = policy["mix"].clone();
                let mix = &mut policy["mix"];
                if let Some(first) = first {
                    mix["first"] = json!(first);
                }
                for (key, value) in [
                    ("critical", critical),
                    ("directed", directed),
                    ("dependency", dependency),
                    ("improvement", improvement),
                    ("evolution", evolution),
                ] {
                    if let Some(weight) = value {
                        ensure!(
                            (1..=100).contains(&weight),
                            "Use a work weight between 1 and 100"
                        );
                        mix[key] = json!(weight);
                    }
                }
                ensure!(
                    *mix != before,
                    "Specify at least one different work weight or priority rule"
                );
                expected
            }
        };
        ensure!(
            current["expected"] == expected,
            "Run focus show again to review the current settings"
        );
        Ok(json!({"op":"set_project_focus","policy":policy,"expected":expected}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_rejects_ambiguous_or_empty_weights() {
        for wrong in [
            vec![],
            vec!["first=15", "first=30"],
            vec!["none=0"],
            vec!["=40"],
            vec!["second=7.5"],
            vec!["second=101"],
        ] {
            assert!(split(wrong.into_iter().map(str::to_owned).collect()).is_err());
        }
        assert_eq!(
            split(vec!["first=3".into(), "second=1".into()]).unwrap()["shares"],
            json!({"first":3,"second":1})
        );
    }
}
