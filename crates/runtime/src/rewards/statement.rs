//! The owner's light client checks proofs. We authenticate its read-only
//! statement against a separately confirmed source and the active pairing.
//! Never use this display record to admit paid work, set spending limits,
//! determine technical reputation or authorize a transaction.
use super::*;
use std::collections::BTreeSet;

pub const DOMAIN: &str = "kithrail/verified-account-statement/v1";
const OBSERVER: &str = "kithrail/account-observer/v1";

pub type SignedStatement = Signed<Statement>;

/// Wire order is signed. Amounts stay in canonical decimal base units on
/// both sides of the native bridge, including when a browser displays them.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    pub version: u16,
    pub observer: String,
    pub network: String,
    pub chain_id: u64,
    pub device: String,
    pub activation: String,
    pub address: String,
    pub observed_at: u64,
    pub height: u64,
    pub chain_time: u64,
    pub block: String,
    pub state_root: String,
    pub nonce: String,
    pub balance_wei: String,
    pub claimed_wei: String,
    pub credits: Option<Entitlement>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entitlement {
    pub earned_wei: String,
    pub agents: Vec<Attribution>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attribution {
    pub agent: String,
    pub earned_wei: String,
    pub available_wei: String,
}

pub(super) const MAX_WEI: u128 = 42_000_000 * 1_000_000_000_000_000_000;
const FRESH: u64 = 600;

fn parse(text: &str, bound: u128) -> Result<u128> {
    ensure!(
        text.len() <= 26
            && !text.is_empty()
            && text.bytes().all(|b| b.is_ascii_digit())
            && (text.len() == 1 || !text.starts_with('0')),
        "invalid statement amount"
    );
    let value = text.parse::<u128>()?;
    ensure!(value <= bound, "statement amount exceeds chain limit");
    Ok(value)
}
pub(super) fn amount(text: &str) -> Result<u128> {
    parse(text, MAX_WEI)
}
fn nonce(text: &str) -> Result<u128> {
    parse(text, u64::MAX as u128)
}

impl Statement {
    fn source(&self) -> String {
        digest(&(OBSERVER, &self.network, &self.observer))
    }

    fn check(&self, active: &Activation, device: &str) -> Result<()> {
        let pair = &active.pairing.challenge;
        pairing::network(self.chain_id)?;
        ensure!(
            self.version == 1
                && self.chain_id == pair.value.chain_id
                && self.device == device
                && self.device == pair.value.device
                && self.activation == pair.hash()
                && self.address == pair.value.address
                && pair
                    .value
                    .contract
                    .as_ref()
                    .is_none_or(|p| p.network == self.network),
            "statement belongs to a different wallet or pairing"
        );
        ensure!(
            self.observed_at >= active.at
                && self.height > 0
                && self.chain_time > 0
                && [&self.network, &self.state_root, &self.block]
                    .iter()
                    .all(|s| valid_hash(s) && s.bytes().any(|b| b != b'0')),
            "missing finality reference"
        );
        nonce(&self.nonce)?;
        amount(&self.balance_wei)?;
        let claimed = amount(&self.claimed_wei)?;
        if let Some(c) = &self.credits {
            ensure!(
                (1..=32).contains(&c.agents.len()),
                "wrong number of disclosed agents"
            );
            let total = amount(&c.earned_wei)?;
            let mut ids = BTreeSet::new();
            let mut paid = 0;
            let mut remaining = 0;
            for a in &c.agents {
                ensure!(
                    valid_hash(&a.agent)
                        && a.agent.bytes().any(|b| b != b'0')
                        && ids.insert(&a.agent),
                    "invalid or duplicate statement agent"
                );
                let earned = amount(&a.earned_wei)?;
                let available = amount(&a.available_wei)?;
                // At most 32 entries of MAX_WEI each fit comfortably in u128.
                paid += earned
                    .checked_sub(available)
                    .context("claim above entitlement")?;
                remaining += available;
            }
            ensure!(
                paid <= claimed && remaining + claimed <= total,
                "inconsistent reward statement"
            );
        }
        Ok(())
    }

    fn follows(&self, old: &Self) -> Result<()> {
        ensure!(
            self.source() == old.source(),
            "forget the existing observer before changing sources"
        );
        ensure!(
            self.height >= old.height
                && self.observed_at >= old.observed_at
                && self.chain_time >= old.chain_time
                && nonce(&self.nonce)? >= nonce(&old.nonce)?
                && amount(&self.claimed_wei)? >= amount(&old.claimed_wei)?,
            "older account statement"
        );
        let same = self.height == old.height;
        if same {
            ensure!(
                self.block == old.block
                    && self.chain_time == old.chain_time
                    && self.state_root == old.state_root
                    && self.nonce == old.nonce
                    && self.balance_wei == old.balance_wei
                    && self.claimed_wei == old.claimed_wei,
                "conflicting statement for the same block"
            );
        } else {
            ensure!(
                self.block != old.block && self.chain_time > old.chain_time,
                "inconsistent chain progress"
            );
        }
        // Permission can change between observations. Compare every common entry.
        if let (Some(a), Some(b)) = (&old.credits, &self.credits) {
            ensure!(
                amount(&b.earned_wei)? >= amount(&a.earned_wei)?
                    && (!same || a.earned_wei == b.earned_wei),
                "inconsistent cumulative rewards"
            );
            for new in &b.agents {
                if let Some(prev) = a.agents.iter().find(|other| other.agent == new.agent) {
                    let x = amount(&prev.earned_wei)?;
                    let y = amount(&new.earned_wei)?;
                    ensure!(
                        y >= x
                            && y - amount(&new.available_wei)? >= x - amount(&prev.available_wei)?
                            && (!same || (y == x && prev.available_wei == new.available_wei)),
                        "inconsistent agent rewards"
                    );
                }
            }
        }
        Ok(())
    }
}

pub(super) fn import(
    active: &mut Activation,
    signed: SignedStatement,
    pin: Option<String>,
    device: &str,
    now: u64,
) -> Result<()> {
    let v = &signed.value;
    kithrail_identity::check_operator_key(&v.observer)?;
    signed.verify(DOMAIN, &v.observer)?;
    v.check(active, device)?;
    ensure!(
        (now.saturating_sub(FRESH)..=now).contains(&v.observed_at),
        "import a statement observed within the last ten minutes"
    );
    if let Some(source) = pin {
        ensure!(source == v.source(), "light client source mismatch");
    } else {
        ensure!(
            active.statement.is_some(),
            "check the source on the trusted light client first"
        );
    }
    if let Some(prior) = &active.statement {
        v.follows(&prior.value)?;
        ensure!(
            !active.account_historical || v.observed_at > prior.value.observed_at,
            "import a newer account observation"
        );
    }
    active.statement = Some(signed);
    active.account_historical = false;
    Ok(())
}

pub(super) fn view(active: &Activation, device: &str, at: u64) -> Result<Value> {
    let Some(signed) = &active.statement else {
        return Ok(Value::Null);
    };
    let v = &signed.value;
    signed.verify(DOMAIN, &v.observer)?;
    v.check(active, device)?;
    let available = v
        .credits
        .as_ref()
        .map(|c| -> Result<String> {
            Ok((amount(&c.earned_wei)? - amount(&v.claimed_wei)?).to_string())
        })
        .transpose()?;
    Ok(json!({
        "source":v.source(), "network":v.network, "height":v.height, "block":v.block,
        "state_root":v.state_root, "observed_at":v.observed_at, "chain_time":v.chain_time,
        "stale": active.account_historical || !(at.saturating_sub(FRESH)..=at).contains(&v.observed_at),
        "nonce":v.nonce, "balance_wei":v.balance_wei, "claimed_wei":v.claimed_wei,
        "available_wei":available, "credits":v.credits
    }))
}
