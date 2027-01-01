//! Reserve an objective locally before its first paid permit. This is a
//! restriction only. Neither a wallet connection nor work authority is added.
use super::*;
use kithrail_identity::Charter;

mod create;
mod issues;
pub use create::Draft;

fn assignment<'a>(
    state: &'a Inner,
    charter: &Charter,
    v: &View,
    project: &str,
) -> Result<&'a Assignment> {
    let queue = &state.farm;
    let now = now();
    queue.check_time(now)?;
    let policy = charter.current();
    policy.execution_grant(&queue.device, now)?;
    ensure!(
        policy.epoch == v.epoch && v.project == project,
        "project authority changed"
    );
    ensure!(
        queue.conditions.holds.len() < MAX_PENDING,
        "too many conditioned objectives"
    );
    state
        .settings
        .projects
        .get(project)
        .filter(|a| a.covers(v))
        .context("assign the current project on this device before creating a hold")
}

fn restricted(
    queue: &Queue,
    project: &str,
    objective: &str,
    mode: Mode,
    token: &str,
) -> Result<Queue> {
    let key = target(project, objective);
    ensure!(
        !queue.active.contains_key(&key) && !queue.conditions.holds.contains_key(&key),
        "this objective already has payment terms. Review the existing hold"
    );
    let mut next = queue.clone();
    next.conditions.holds.insert(
        key,
        Hold {
            project: project.to_owned(),
            objective: objective.to_owned(),
            mode,
            revision: Some(digest(&("farm-owner-hold/v1", token))),
        },
    );
    if let Some(grant) = next.grants.get_mut(project) {
        // An inspection from before this decision cannot admit work.
        grant.objective_tokens.insert(objective.to_owned(), id());
    }
    next.revision += 1;
    Ok(next)
}

#[derive(Serialize)]
pub(super) struct Selection {
    pub project: Id,
    pub objective: Id,
    pub revision: u32,
    pub mode: Mode,
}

impl Selection {
    // Run this on the preview and again inside the local write transaction.
    // The state lock protects dispatch. The store transaction protects
    // against changes arriving through project synchronization.
    fn terms(&self, state: &Inner, charter: &Charter, v: &View) -> Result<Id> {
        let queue = &state.farm;
        let assignment = assignment(state, charter, v, &self.project)?;
        let key = target(&self.project, &self.objective);
        ensure!(
            !queue.active.contains_key(&key) && !queue.conditions.holds.contains_key(&key),
            "this objective already has payment terms. Review the existing hold"
        );
        let o = v
            .objectives
            .get(&self.objective)
            .context("unknown objective")?;
        let tasks = v
            .tasks
            .values()
            .filter(|t| t.objective == o.id && t.revision == o.revision)
            .collect::<Vec<_>>();
        ensure!(
            o.revision == self.revision
                && !v.dismissed.contains(&o.id)
                && (!o.planned || tasks.iter().any(|t| !t.cancelled && t.accepted.is_none())),
            "choose the current revision of an outstanding objective"
        );
        ensure!(
            !provider_running(state, v, &o.id),
            "local agent work has started. Stop it and review the objective again"
        );
        Ok(digest(&(
            "farm-hold/v1",
            self,
            &queue.device,
            // A concurrent permit for another objective does not alter
            // this choice. Only bind the selected scheduler scope here.
            queue
                .grants
                .get(&self.project)
                .map(|g| g.authorization(&o.id)),
            charter.head(),
            assignment,
            digest(&v.spec),
            &v.project_control,
            &v.organization_control,
            o,
            v.goals.get(&o.id),
            tasks,
        )))
    }

    pub(super) fn apply(
        self,
        rt: &Runtime,
        state: &mut Inner,
        approval: Option<Id>,
        at: u64,
    ) -> Result<Value> {
        // The same local preview slot is shared with pinning. A stale reply
        // cannot replace a newer selection or be reused after a restart.
        let pending = state.farm.preview.take();
        ensure!(
            matches!(self.mode, Mode::Reward | Mode::Funded),
            "a payment hold requires reward or funded terms"
        );
        let applied = approval.is_some();
        let (spec, token) = if let Some(token) = approval {
            let old = pending.context("review the payment hold again")?;
            let next = restricted(
                &state.farm,
                &self.project,
                &self.objective,
                self.mode,
                &token,
            )?;
            let spec = rt.db.set_local_if(
                KEY,
                &state.farm.conditions,
                &next.conditions,
                &self.project,
                |charter, view| {
                    let terms = self.terms(state, charter, view)?;
                    ensure!(
                        old.current(&token, &terms, now()),
                        "payment hold changed or expired. Review it again"
                    );
                    Ok(digest(&view.spec))
                },
            )?;
            state.farm = next;
            (spec, token)
        } else {
            let view = rt.access(&self.project)?;
            let terms = self.terms(state, &rt.db.charter(&self.project)?, &view)?;
            let preview = pin::Preview::new(terms, at);
            let token = preview.token.clone();
            state.farm.preview = Some(preview);
            (digest(&view.spec), token)
        };
        Ok(
            json!({"project":self.project,"objective":self.objective,"revision":self.revision,
            "mode":self.mode,"project_spec":spec,"device":state.farm.device,
            "approval":token,"applied":applied}),
        )
    }
}
