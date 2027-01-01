//! Only the ordinary revision-one objective is shared. The originating
//! device commits its restriction before any local provider can dispatch.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub(in crate::farm) project: Id,
    title: String,
    #[serde(default)]
    priority: Priority,
    from_baseline: Option<BaselineSource>,
    goal: Option<GoalInput>,
    mode: Mode,
}

impl Draft {
    pub(in crate::farm) fn apply(
        self,
        rt: &Runtime,
        state: &mut Inner,
        approval: Option<Id>,
        at: u64,
    ) -> Result<Value> {
        let pending = state.farm.preview.take();
        ensure!(
            matches!(self.mode, Mode::Reward | Mode::Funded)
                && state.farm.public.paid(&self.project).is_none(),
            "choose reward or funded terms on an independently assigned project"
        );
        ensure!(
            !self.title.trim().is_empty() && self.title.len() <= 16_384,
            "invalid objective"
        );
        let draft = serde_json::to_value(&self)?;
        let project = &self.project;
        let original = rt.access(project)?;
        let spec = digest(&original.spec);
        let goal = self
            .goal
            .map(|g| g.resolve(&original.spec))
            .transpose()?
            .flatten();
        let source = self
            .from_baseline
            .as_ref()
            .map(|_| format!("baseline/{project}"));
        let terms =
            |charter: &Charter, view: &View, report: Option<baseline::Baseline>| -> Result<Id> {
                let assigned = assignment(state, charter, view, project)?;
                ensure!(
                    digest(&view.spec) == spec,
                    "project changed. Review the objective again"
                );
                if let Some(input) = &self.from_baseline {
                    input.verify(
                        state,
                        view,
                        &report.context("baseline no longer available")?,
                    )?;
                }
                Ok(digest(&(
                    "farm-create-held/v1",
                    &draft,
                    &state.farm.device,
                    charter.head(),
                    assigned,
                    &spec,
                    &view.project_control,
                    &view.organization_control,
                    state.farm.grants.get(project).map(|grant| &grant.token),
                )))
            };
        let (token, objective) = if let Some(token) = approval {
            let preview = pending.context("review the objective and payment terms again")?;
            let objective = id();
            let next = restricted(&state.farm, project, &objective, self.mode, &token)?;
            let action = goals::objective(objective.clone(), 1, self.title, self.priority, goal);
            rt.db.append_objective_with_local(
                project,
                action,
                (KEY, &state.farm.conditions, &next.conditions),
                source.as_deref(),
                |charter, view, report| {
                    let reviewed = terms(charter, view, report)?;
                    ensure!(
                        preview.current(&token, &reviewed, now()),
                        "objective or hold changed or expired. Review them again"
                    );
                    Ok(())
                },
            )?;
            state.farm = next;
            state.interrupt_discovery(project);
            (token, Some(objective))
        } else {
            let report = source
                .as_deref()
                .map(|key| rt.db.local(key))
                .transpose()?
                .flatten();
            let checked = terms(&rt.db.charter(project)?, &original, report)?;
            let preview = pin::Preview::new(checked, at);
            let token = preview.token.clone();
            state.farm.preview = Some(preview);
            (token, None)
        };
        Ok(
            json!({"project":project,"objective":objective,"project_spec":spec,
            "mode":self.mode,"draft":draft,"device":state.farm.device,
            "approval":token,"applied":objective.is_some()}),
        )
    }
}
