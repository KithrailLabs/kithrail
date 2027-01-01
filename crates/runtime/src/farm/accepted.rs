//! A local device can confirm its queue accepted a specific funded permit.
//! This is a snapshot of authorization at one instant, never a new permit.
use super::*;

const DOMAIN: &str = "kithrail/farm/funded-acceptance/v1";

// Order is part of the signature and shared with the delivery verifier.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Acceptance {
    version: u16,
    device: Id,
    inspection: Id,
    lease_id: Id,
    permit: Id,
    checked_at: u64,
    expires_at: u64,
}

impl Inspection {
    /// Check the returned statement against the exact typed local request
    /// before exporting. Preserve the signed field order in the private file.
    pub fn checked_acceptance(&self, reply: Value) -> Result<Vec<u8>> {
        let signed: Signed<Acceptance> = serde_json::from_value(reply)?;
        signed.verify(DOMAIN, &self.device)?;
        let a = &signed.value;
        let at = now();
        ensure!(
            self.version == 1
                && self.mode == Mode::Funded
                && a.version == 1
                && a.device == self.device
                && a.inspection == digest(self)
                && hash(&a.lease_id)
                && hash(&a.permit)
                && a.checked_at <= at
                && at - a.checked_at < 5
                && at < a.expires_at
                && a.expires_at - a.checked_at <= 3600,
            "expected a fresh acceptance for this funded inspection"
        );
        Ok(serde_json::to_vec(&signed)?)
    }
}

impl Runtime {
    pub(super) fn accepted_funding(&self, state: &Inner, i: &Inspection) -> Result<Value> {
        let identity = self.db.identity();
        let grant = state.farm.grant(&i.project, now())?;
        ensure!(
            i.version == 1
                && i.mode == Mode::Funded
                && grant.mode == Mode::Funded
                && i.signer == grant.signer
                && i.device == identity.id()
                && !self.stop.is_cancelled(),
            "a current funded grant for this device and scheduler is required"
        );
        let _reward = self
            .reward_gate
            .try_lock()
            .context("wallet status changing")?;
        let key = target(&i.project, &i.objective);
        let active = state.farm.active.contains_key(&key);
        let before = active.then(|| self.db.record_ids(&i.project)).transpose()?;
        let view = self.access(&i.project)?;
        ensure!(
            self.farm_scope(state, &view, &i.objective, &i.agent, i.kind, i.mode)? == i.scope,
            "funded inspection no longer matches this project and worker"
        );
        let Some(records) = before else {
            ensure!(
                !grant.stopped.contains(&key),
                "the funded permit has stopped"
            );
            return Ok(json!({"pending":true}));
        };
        ensure!(
            records == self.db.record_ids(&i.project)? && self.db.pending(&i.project)? == 0,
            "project changed during funded acceptance"
        );
        let at = now();
        let p = state
            .farm
            .lease(&key, at)
            .context("funded permit expired")?;
        ensure!(
            p.version == i.version
                && p.signer == i.signer
                && p.device == i.device
                && p.project == i.project
                && p.objective == i.objective
                && p.agent == i.agent
                && p.scope == i.scope
                && p.kind == i.kind
                && p.mode == i.mode
                && p.issued_at >= grant.activated
                && p.expires_at <= grant.expires_at
                && state.farm.conditions.used.get(&p.nonce) == Some(&p.expires_at)
                && state
                    .farm
                    .conditions
                    .holds
                    .get(&key)
                    .is_some_and(|h| h.mode == Mode::Funded
                        && h.revision.as_ref() == Some(&digest(&("farm-accepted-lease/v1", p)))),
            "active lease does not match the funded inspection"
        );
        let statement = Acceptance {
            version: 1,
            device: i.device.clone(),
            inspection: digest(i),
            lease_id: p.nonce.clone(),
            permit: digest(p),
            checked_at: at,
            expires_at: p.expires_at,
        };
        Ok(serde_json::to_value(identity.sign(DOMAIN, statement))?)
    }
}
