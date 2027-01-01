//! Pin one public scheduler key without giving the renderer a direct
//! authorization method. Only one local owner preview can be live.
use super::*;

const LIFETIME: u64 = 120;

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub project: Id,
    pub signer: Id,
    pub mode: Mode,
    pub hours: u16,
    #[serde(default)]
    pub watch: bool,
}

#[derive(Clone)]
pub(super) struct Preview {
    terms: Id,
    pub(super) token: Id,
    issued_at: u64,
    deadline: Instant,
}

impl Preview {
    pub(super) fn new(terms: Id, at: u64) -> Self {
        Self {
            token: digest(&("farm-pin-review/v1", id(), &terms)),
            terms,
            issued_at: at,
            deadline: Instant::now() + Duration::from_secs(LIFETIME),
        }
    }

    pub(super) fn current(&self, token: &str, terms: &str, at: u64) -> bool {
        self.token == token
            && self.terms == terms
            && at >= self.issued_at
            && at - self.issued_at < LIFETIME
            && Instant::now() < self.deadline
    }
}

impl Inner {
    pub(super) fn install_scheduler(
        &mut self,
        choice: Choice,
        reviewed: Option<Id>,
        inbox: Option<inbox::Session>,
        at: u64,
    ) -> Value {
        self.revoke_farm(&choice.project);
        self.farm.observed = at;
        let seconds = u64::from(choice.hours) * 3600;
        self.farm.grants.insert(
            choice.project,
            Grant {
                signer: choice.signer,
                mode: choice.mode,
                activated: at,
                expires_at: at + seconds,
                token: id(),
                objective_tokens: Map::new(),
                stopped: Default::default(),
                deadline: Instant::now() + Duration::from_secs(seconds),
                reviewed,
                inbox,
            },
        );
        self.farm.status()
    }
}

impl Runtime {
    pub(super) fn check_scheduler(&self, state: &Inner, choice: &Choice, at: u64) -> Result<View> {
        state.farm.check_time(at)?;
        ensure!(
            (1..=24).contains(&choice.hours)
                && choice.signer != self.db.identity().id()
                && kithrail_identity::check_operator_key(&choice.signer).is_ok(),
            "pin a separate public scheduler key for 1 to 24 hours"
        );
        let view = self.access(&choice.project)?;
        ensure!(
            state
                .settings
                .projects
                .get(&choice.project)
                .is_some_and(|a| a.covers(&view)),
            "assign this project before authorizing a scheduler"
        );
        self.db
            .charter(&choice.project)?
            .current()
            .execution_grant(&self.db.identity().id(), at)?;
        Ok(view)
    }

    pub(super) fn public_scheduler_scope(&self, view: &View, mode: Mode) -> Result<Id> {
        self.terms(view, mode).map(|(scope, _)| scope)
    }

    fn terms(&self, view: &View, mode: Mode) -> Result<(Id, Value)> {
        let recipient = match mode {
            Mode::Personal | Mode::Volunteer => None,
            Mode::Reward | Mode::Funded => Some(self.farm_recipient(view)?),
        };
        let policy = self.db.charter(&view.project)?;
        ensure!(
            view.epoch == policy.current().epoch,
            "project policy changed"
        );
        let scope = digest(&(
            "farm-owner-scope/v1",
            self.db.identity().id(),
            &view.project,
            policy.head(),
            digest(&view.spec),
            mode,
            &recipient,
        ));
        let public =
            recipient.map(|(_, chain_id, address)| json!({"chain_id":chain_id,"address":address}));
        Ok((scope, json!(public)))
    }

    pub(super) fn check_pin(&self, view: &View, mode: Mode, reviewed: &str) -> Result<()> {
        ensure!(
            self.terms(view, mode)?.0 == reviewed,
            "scheduler scope changed. Revoke it and inspect the new terms"
        );
        Ok(())
    }

    pub(super) fn pin_farm(
        &self,
        state: &mut Inner,
        choice: Choice,
        approval: Option<Id>,
        at: u64,
    ) -> Result<Value> {
        // Consume a preview even on a stale or altered reply. A cancellation
        // never overwrites existing authority or removes a payment hold.
        let pending = state.farm.preview.take();
        let view = self.check_scheduler(state, &choice, at)?;
        ensure!(
            !state.farm.grants.contains_key(&choice.project),
            "revoke the current scheduler before pinning another one"
        );
        if choice.watch {
            self.watch_allowed(state, &view, &choice.signer, choice.mode, at)?;
        }
        let _reward = if matches!(choice.mode, Mode::Reward | Mode::Funded) {
            Some(
                self.reward_gate
                    .try_lock()
                    .context("reward status is changing. Try again")?,
            )
        } else {
            None
        };
        let (scope, recipient) = self.terms(&view, choice.mode)?;
        let terms = digest(&("farm-pin/v1", &choice, &scope, state.farm.revision));
        if let Some(token) = approval {
            let old = pending.context("review the scheduler again")?;
            ensure!(
                old.current(&token, &terms, at),
                "scheduler approval expired or changed. Review the current terms"
            );
            let inbox = if choice.watch {
                Some(self.new_inbox(state, &token)?)
            } else {
                None
            };
            return Ok(state.install_scheduler(choice, Some(scope), inbox, at));
        }
        let preview = Preview::new(terms, at);
        let token = preview.token.clone();
        state.farm.preview = Some(preview);
        Ok(
            json!({"choice":choice,"approval":token,"policy":scope,"project_spec":digest(&view.spec),
            "device":self.db.identity().id(),"recipient":recipient,
            "inbox":choice.watch.then(||inbox::name(&token))}),
        )
    }
}
