//! Payment terms apply only to this publisher. A GitHub issue has a stable
//! objective ID, so its restriction can commit with the signed import.
use super::*;

impl Inner {
    pub(crate) fn check_issue_hold(
        &self,
        charter: &Charter,
        view: &View,
        mode: Mode,
    ) -> Result<()> {
        ensure!(
            matches!(mode, Mode::Reward | Mode::Funded)
                && self.farm.public.paid(&view.project).is_none(),
            "choose reward or funded terms on an independently assigned project"
        );
        assignment(self, charter, view, &view.project)?;
        Ok(())
    }
}

impl Runtime {
    pub(crate) fn append_held_issue<T: serde::de::DeserializeOwned>(
        &self,
        state: &mut Inner,
        project: &str,
        action: Action,
        mode: Mode,
        source: &str,
        check: impl FnOnce(T) -> Result<()>,
    ) -> Result<()> {
        let Action::ImportIssue { issue, .. } = &action else {
            bail!("only GitHub issues can use this hold")
        };
        let next = restricted(&state.farm, project, &issue.objective_id(), mode, &id())?;
        self.db.append_objective_with_local(
            project,
            action,
            (KEY, &state.farm.conditions, &next.conditions),
            Some(source),
            |charter, view, consent| {
                state.check_issue_hold(charter, view, mode)?;
                check(consent.context("inspect and confirm this issue source again")?)
            },
        )?;
        state.farm = next;
        Ok(())
    }
}
