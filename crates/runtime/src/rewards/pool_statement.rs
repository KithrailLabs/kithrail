//! Local display of the observer's latest selection of funded pool tickets.
//! This record has no role in authorizing work, claims or wallet operations.
//! Excluded tickets carry no amount. Prior payments already affect the balance.
use super::*;

pub(super) const DOMAIN: &str = "kithrail/verified-pool-statement/v1";
pub type SignedPoolStatement = Signed<PoolStatement>;

// The observer signs this exact wire order. Keep the network out of Core.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoolStatement {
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
    pub expires_at: u64,
    pub tickets: Vec<Ticket>,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub project: String,
    pub ticket: String,
    pub status: Status,
    pub credited_wei: Option<String>,
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Claimed,
    Unclaimed,
    Excluded,
}

#[derive(Default)]
struct Totals {
    claimed: u128,
    outstanding: u128,
    excluded: usize,
}

fn reference(id: &str) -> bool {
    valid_hash(id) && id.bytes().any(|b| b != b'0')
}

impl Ticket {
    fn key(&self) -> (&str, &str) {
        (&self.project, &self.ticket)
    }
}

impl PoolStatement {
    fn totals(&self) -> Result<Totals> {
        ensure!(
            (1..=32).contains(&self.tickets.len())
                && self.tickets.windows(2).all(|p| p[0].key() < p[1].key()),
            "select one to 32 distinct project tickets in order"
        );
        let mut sums = Totals::default();
        for row in &self.tickets {
            ensure!(
                reference(&row.project) && reference(&row.ticket),
                "invalid project ticket reference"
            );
            let dest = match row.status {
                Status::Excluded => {
                    ensure!(row.credited_wei.is_none(), "excluded ticket has an amount");
                    sums.excluded += 1;
                    continue;
                }
                Status::Claimed => &mut sums.claimed,
                Status::Unclaimed => &mut sums.outstanding,
            };
            let amount =
                statement::amount(row.credited_wei.as_deref().context("missing pool share")?)?;
            ensure!(amount > 0, "empty pool share");
            *dest = dest.checked_add(amount).context("share total overflow")?;
        }
        // Past payments may reuse KITH. Only open credits coexist in escrow.
        ensure!(
            sums.outstanding <= statement::MAX_WEI,
            "invalid outstanding pool total"
        );
        Ok(sums)
    }

    fn follows(&self, old: &Self) -> Result<()> {
        let same = self.height == old.height;
        ensure!(
            self.observed_at >= old.observed_at
                && self.height >= old.height
                && if same {
                    self.chain_time == old.chain_time
                        && self.block == old.block
                        && self.state_root == old.state_root
                } else {
                    self.chain_time > old.chain_time && self.block != old.block
                },
            "earlier or conflicting pool observation"
        );
        if same && self.tickets == old.tickets {
            ensure!(
                self.observed_at > old.observed_at && self.expires_at <= old.expires_at,
                "repeated pool observation or extended expiry"
            );
        }
        for new in &self.tickets {
            if let Some(prior) = old.tickets.iter().find(|t| t.key() == new.key())
                && prior.status != Status::Excluded
                && new.status != Status::Excluded
            {
                ensure!(
                    prior.credited_wei == new.credited_wei
                        && (prior.status == new.status
                            || (!same && prior.status == Status::Unclaimed)),
                    "conflicting pool payment"
                );
            }
        }
        Ok(())
    }
}

// The account statement and its source have already been verified by the
// caller. An independent file can neither establish nor rotate that pin.
fn verify(
    active: &Activation,
    signed: &SignedPoolStatement,
    device: &str,
) -> Result<(Totals, bool)> {
    let v = &signed.value;
    let account = &active
        .statement
        .as_ref()
        .context("verify an account statement first")?
        .value;
    ensure!(
        v.version == 1
            && v.observer == account.observer
            && v.network == account.network
            && v.chain_id == account.chain_id
            && v.device == device
            && v.device == account.device
            && v.activation == account.activation
            && v.address == account.address,
        "pool statement does not match the paired account and its observer"
    );
    signed.verify(DOMAIN, &v.observer)?;
    ensure!(
        v.observed_at >= active.at
            && v.expires_at > v.observed_at
            && v.expires_at - v.observed_at <= 60
            && v.height > 0
            && v.chain_time > 0
            && reference(&v.block)
            && reference(&v.state_root),
        "invalid pool statement time or block"
    );
    let current = if account.height == v.height {
        account.block == v.block
            && account.state_root == v.state_root
            && account.chain_time == v.chain_time
    } else {
        v.height > account.height && v.chain_time > account.chain_time && v.block != account.block
    };
    Ok((v.totals()?, current))
}

pub(super) fn import(
    active: &mut Activation,
    signed: SignedPoolStatement,
    device: &str,
    at: u64,
) -> Result<()> {
    statement::view(active, device, at)?;
    let (_, current) = verify(active, &signed, device)?;
    let v = &signed.value;
    ensure!(
        current && (v.observed_at..v.expires_at).contains(&at),
        "refresh the selected tickets at the current certified block"
    );
    if let Some(old) = &active.pool_statement {
        verify(active, old, device)?;
        v.follows(&old.value)?;
        ensure!(
            !active.pool_historical || v.observed_at > old.value.observed_at,
            "import a newer pool observation"
        );
    }
    active.pool_statement = Some(signed);
    active.pool_historical = false;
    Ok(())
}

pub(super) fn view(active: &Activation, device: &str, at: u64) -> Result<Option<Value>> {
    let Some(signed) = &active.pool_statement else {
        return Ok(None);
    };
    let (sums, current) = verify(active, signed, device)?;
    let v = &signed.value;
    // Only expose the selected totals to the dashboard. The signed ticket
    // inventory stays in local encrypted storage and the owner's private file.
    Ok(Some(json!({
        "height": v.height, "block": v.block, "observed_at": v.observed_at,
        "expires_at": v.expires_at,
        "stale": active.pool_historical || !current || !(v.observed_at..v.expires_at).contains(&at),
        "tickets": v.tickets.len(), "excluded": sums.excluded,
        "claimed_wei": sums.claimed.to_string(), "outstanding_wei": sums.outstanding.to_string()
    })))
}
