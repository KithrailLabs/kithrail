//! Authenticated local bridge between the inspected worker and the wallet
//! the owner activated. The scheduler receives no key or payment authority.
use super::*;
use crate::farm::{Inspection, Kind, Mode, Request};

const DOMAIN: &str = "kithrail/farm-assignment/v1";
const OBJECTIVE_DOMAIN: &str = "kithrail/farm-objective-witness/v1";
const MAX_AGE: u64 = 24 * 3600;
const MAX_BYTES: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    version: u16,
    device: Id,
    registration: Id,
    inspect: Id,
    issued_at: u64,
    expires_at: u64,
}

/// Only a digest of Core's live, independently scoped ObjectiveBrief is
/// included. No caller-provided text, instruction or roster is ever signed.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ObjectiveWitness {
    version: u16,
    device: Id,
    registration: Id,
    inspect: Id,
    brief: Id,
    issued_at: u64,
    expires_at: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipient {
    pair: PairingResponse,
    registration: Signed<Registration>,
    assignment: Signed<Assignment>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FarmBinding {
    inspect: Inspection,
    binding: Recipient,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    objective_witness: Option<Signed<ObjectiveWitness>>,
}

pub struct CheckedFarmExport {
    pub inspect: Value,
    pub binding: Vec<u8>,
    pub objective_witness: Option<Vec<u8>>,
}

impl FarmBinding {
    fn verify(&self, device: &str, at: u64) -> Result<()> {
        let inspect = &self.inspect;
        let proof = &self.binding;
        let pair = &proof.pair;
        let c = &pair.challenge.value;
        let record = &proof.registration.value;
        let assignment = &proof.assignment.value;
        // Recheck the original proof of possession. The challenge lifetime
        // governs enrollment. The separate assignment governs this export.
        let confirmed = pair
            .contract_consent
            .as_ref()
            .map_or(c.issued_at, |r| r.value.observed_at);
        pair.verify(&pair.challenge, device, confirmed)?;
        ensure!(
            confirmed <= record.activated_at,
            "registration precedes wallet approval"
        );
        proof.registration.verify(REGISTRATION, device)?;
        proof.assignment.verify(DOMAIN, device)?;
        ensure!(
            inspect.version == 1
                && inspect.device == device
                && matches!(inspect.mode, Mode::Reward | Mode::Funded)
                && record.version == 1
                && record.worker == "agent"
                && record.device == device
                && record.activation == pair.challenge.hash()
                && record.chain_id == c.chain_id
                && record.address == c.address
                && record.project == digest(&("contribution/scope/v1", &inspect.project))
                && record.participant
                    == digest(&(
                        "contribution/participant/v1",
                        &record.project,
                        &inspect.agent
                    ))
                && record.activated_at >= c.issued_at
                && record.activated_at <= assignment.issued_at,
            "payment registration does not match this worker, project or wallet"
        );
        ensure!(
            assignment.version == 1
                && assignment.device == device
                && assignment.registration == digest(&proof.registration)
                && assignment.inspect == digest(inspect)
                && assignment.issued_at <= at
                && at < assignment.expires_at
                && assignment.expires_at - assignment.issued_at <= MAX_AGE,
            "payment binding is stale or describes a different assignment"
        );
        if let Some(witness) = &self.objective_witness {
            witness.verify(OBJECTIVE_DOMAIN, device)?;
            let proof = &witness.value;
            ensure!(
                inspect.kind == Kind::Implement
                    && inspect.mode == Mode::Reward
                    && proof.version == 1
                    && proof.device == device
                    && proof.registration == assignment.registration
                    && proof.inspect == assignment.inspect
                    && proof.issued_at == assignment.issued_at
                    && proof.expires_at == assignment.expires_at
                    && valid_hash(&proof.brief)
                    && proof.brief != "0".repeat(64),
                "the objective witness and payment binding describe different assignments"
            );
        }
        Ok(())
    }

    /// Return the ordinary payload separately. The private proof must only
    /// be written to a new owner-only file and must never be sent to stdout.
    pub fn checked_parts(&self, device: &str, request: &Request) -> Result<(Value, Vec<u8>)> {
        let export = self.checked_export(device, request)?;
        ensure!(
            export.objective_witness.is_none(),
            "save the objective witness separately"
        );
        Ok((export.inspect, export.binding))
    }

    pub fn checked_export(&self, device: &str, request: &Request) -> Result<CheckedFarmExport> {
        let inspect = &self.inspect;
        ensure!(
            matches!(request, Request::Inspect {
                project, objective, agent, kind, mode, binding: true, objective_witness, guided_delivery
            } if project == &inspect.project
                && objective == &inspect.objective
                && agent == &inspect.agent
                && *kind == inspect.kind
                && *mode == inspect.mode
                && (!*guided_delivery || *mode == Mode::Funded)
                && *objective_witness == self.objective_witness.is_some()),
            "different inspection returned by the daemon"
        );
        self.verify(device, now())?;
        let bytes = serde_json::to_vec(&self.binding)?;
        ensure!(bytes.len() <= MAX_BYTES, "payment binding is too large");
        Ok(CheckedFarmExport {
            inspect: serde_json::to_value(inspect)?,
            binding: bytes,
            objective_witness: self
                .objective_witness
                .as_ref()
                .map(serde_json::to_vec)
                .transpose()?,
        })
    }
}

impl Runtime {
    /// Called with the local scheduling state and reward registration held.
    fn dispatch_record(
        &self,
        inspect: Inspection,
        expires_at: u64,
        brief: Option<&ObjectiveBrief>,
    ) -> Result<FarmBinding> {
        let issued_at = now();
        ensure!(
            expires_at > issued_at && expires_at - issued_at <= MAX_AGE,
            "scheduler grant expired"
        );
        let mut active = self
            .reward_session()?
            .filter(|s| s.enabled)
            .and_then(|s| s.active)
            .context("pair the owner wallet first")?;
        let record = active
            .grants
            .remove(&grant(&inspect.project, &inspect.agent))
            .context("register this project worker before exporting a payment binding")?;
        let identity = self.db.identity();
        active
            .pairing
            .verify(&active.pairing.challenge, &identity.id(), active.at)?;
        ensure!(
            record.activated_at >= active.at,
            "stale worker registration"
        );
        let registration = identity.sign(REGISTRATION, record);
        let assignment = identity.sign(
            DOMAIN,
            Assignment {
                version: 1,
                device: identity.id(),
                registration: digest(&registration),
                inspect: digest(&inspect),
                issued_at,
                expires_at,
            },
        );
        let objective_witness = brief.map(|brief| {
            identity.sign(
                OBJECTIVE_DOMAIN,
                ObjectiveWitness {
                    version: 1,
                    device: identity.id(),
                    registration: assignment.value.registration.clone(),
                    inspect: assignment.value.inspect.clone(),
                    brief: digest(brief),
                    issued_at,
                    expires_at,
                },
            )
        });
        let binding = Recipient {
            pair: active.pairing,
            registration,
            assignment,
        };
        let export = FarmBinding {
            inspect,
            binding,
            objective_witness,
        };
        export.verify(&identity.id(), now())?;
        Ok(export)
    }
    pub(crate) fn farm_binding(
        &self,
        inspect: Inspection,
        expires_at: u64,
        brief: Option<&ObjectiveBrief>,
    ) -> Result<Value> {
        Ok(serde_json::to_value(
            self.dispatch_record(inspect, expires_at, brief)?,
        )?)
    }
}
