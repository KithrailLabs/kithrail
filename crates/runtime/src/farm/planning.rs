//! A user can propose the task graph for an objective whose previous permit
//! no longer covers the work. This is an explicit Plan action. It never
//! dispatches a planning agent or changes the hold, grant or payment mode.
use super::*;

fn preview(v: &View, objective: &str, expected: &str) -> Result<(Id, Vec<Work>)> {
    ensure!(!v.paused, "resume this project before proposing a plan");
    let o = v.objectives.get(objective).context("unknown objective")?;
    ensure!(
        goals::can_plan(v, o),
        "this objective no longer needs a plan or its requirements have changed"
    );
    let class = prompts::rules(&o.title);
    let tasks = match v.issue_title(o) {
        Some(headline) => prompts::issue_plan(headline, &class, &v.spec)?,
        None => prompts::rule_plan(&o.title, &class, &v.spec)?,
    };
    check_plan(&tasks)?;
    ensure!(
        prompts::fits_plan_record(&tasks)
            && (v.goals.get(objective).is_none_or(|g| g.target.is_none())
                || Work::room_for_target(&tasks)),
        "the task graph cannot be recorded with all required checks"
    );
    // Include the current repository revisions and the exact rules and target
    // that affect the plan. Unrelated messages should not invalidate approval.
    let approval = digest(&(
        "farm-plan-held/v1",
        expected,
        &v.project,
        v.epoch,
        &v.project_control,
        &v.organization_control,
        digest(&v.spec),
        v.snapshot.as_ref().map(digest),
        o,
        v.origins.get(objective),
        v.goals.get(objective),
        &tasks,
    ));
    Ok((approval, tasks))
}

impl Runtime {
    // farm_exchange holds the state lock through the transaction. A new
    // permit, release or replacement hold cannot slip past the checks below.
    pub(super) fn plan_held(
        &self,
        queue: &Queue,
        project: &str,
        objective: &str,
        expected: &str,
        approval: Option<&str>,
    ) -> Result<Value> {
        let key = target(project, objective);
        let hold = queue
            .conditions
            .holds
            .get(&key)
            .context("no held objective")?;
        ensure!(
            !queue.active.contains_key(&key) && queue.release_revision(hold) == expected,
            "review the current stopped hold before planning"
        );
        let v = self.access(project)?;
        let (reviewed, tasks) = preview(&v, objective, expected)?;
        let o = &v.objectives[objective];
        let response = json!({
            "project":project, "objective":objective, "revision":o.revision, "mode":hold.mode,
            "expected":expected, "approval":reviewed, "applied":approval.is_some(), "tasks":tasks
        });
        let Some(approval) = approval else {
            return Ok(response);
        };
        ensure!(
            approval == reviewed,
            "review this plan again before applying"
        );
        let links = tasks
            .iter()
            .map(|t| task_id(objective, o.revision, &t.key))
            .collect();
        self.db.append_decision_if(
            project,
            Action::Plan { objective:objective.into(), revision:o.revision, tasks },
            Note {
                title: format!("Plan for {}", o.title.chars().take(120).collect::<String>()),
                text: "A project member approved the task graph generated from the objective, project rules and required checks.".into(),
                evidence: vec![],
                alternatives: vec![],
                links,
            },
            |latest| {
                // Recheck peer changes against the exact signed projection
                // receiving both events. The private hold stays off the wire.
                ensure!(preview(latest, objective, expected)?.0 == reviewed,
                    "project or objective changed during plan review");
                Ok(())
            },
        )?;
        self.bump(project);
        Ok(response)
    }
}
