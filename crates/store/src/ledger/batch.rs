//! One non-reloading external cap shared by sequential metered calls.
//! Advancing a batch replaces the reservation ID atomically. There is never a
//! released balance between calls or a second concurrent spending authority.
use super::*;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BatchLimit {
    pub authorization: Id,
    pub calls: u16,
    pub ceiling_micros: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MeteredBatch {
    pub limit: BatchLimit,
    /// Responses recorded before a crash. A higher held count means a request
    /// is running or uncertain and only a final statement may release it.
    pub completed: u64,
}

impl Allowance {
    /// Used both to rank eligible routes and inside the ledger transaction.
    pub fn hold_batch(
        &mut self,
        token: Id,
        cost: Exposure,
        at: u64,
        urgent: bool,
        limit: &BatchLimit,
    ) -> Result<()> {
        ensure!(
            valid_hash(&limit.authorization)
                && (2..=10_000).contains(&limit.calls)
                && u64::from(limit.calls) <= self.capacity
                && cost.units == 1
                && cost.micros > 0
                && limit.ceiling_micros <= self.cap_micros
                && self.billed_micros.checked_add(cost.micros) == Some(limit.ceiling_micros)
                && !self.outstanding.contains_key(&token),
            "invalid metered reservation"
        );
        let mut next = self.clone();
        let mut total = cost;
        if let Some(batch) = &self.batch {
            let (_, held) = self
                .outstanding
                .first_key_value()
                .context("missing metered reservation")?;
            ensure!(
                batch.limit == *limit
                    && self.outstanding.len() == 1
                    && held.micros == total.micros
                    && held.units == batch.completed
                    && batch.completed < u64::from(limit.calls),
                "reconcile the metered reservation before continuing"
            );
            total.units += batch.completed;
            next.outstanding.clear();
        } else {
            next.batch = Some(MeteredBatch {
                limit: limit.clone(),
                completed: 0,
            });
        }
        // Recheck the full cumulative hold against the current time, reserve
        // and hard cap. Failed changes leave the original reservation intact.
        next.hold(token, total, at, urgent)?;
        *self = next;
        Ok(())
    }
}

impl Store {
    pub fn reserve_batch(
        &self,
        account: &str,
        token: Id,
        cost: Exposure,
        urgent: bool,
        limit: &BatchLimit,
    ) -> Result<Allowance> {
        self.change_ledger(account, |a, tx| {
            // A settings import, previous login or restored backup alone
            // cannot enroll a batch. Require the matching local owner grant.
            let data: Vec<u8> = tx
                .query_row(
                    "SELECT data FROM local WHERE id=?1",
                    [format!("account-authorization/{account}")],
                    |r| r.get(0),
                )
                .context("missing account authorization")?;
            ensure!(
                digest(&load::<serde_json::Value>(data)?) == limit.authorization,
                "the account authorization changed"
            );
            let previous = a.outstanding.keys().next().cloned();
            a.hold_batch(token.clone(), cost, now(), urgent, limit)?;
            receipt(
                tx,
                account,
                "reserve",
                &serde_json::json!({
                    "reservation":token,"maximum":a.outstanding[&token],"urgent":urgent,
                    "continued_from":previous,"calls_per_statement":limit.calls
                }),
            )
        })
    }

    /// A successful response counts against the group but settles no money.
    /// Only a provably unsent call can be backed out. Leave ambiguous calls
    /// untouched so a restart cannot turn them into fresh spending authority.
    pub fn finish_batch_call(
        &self,
        account: &str,
        token: &str,
        completed: bool,
    ) -> Result<Allowance> {
        self.change_ledger(account, |a, tx| {
            let batch = a.batch.as_mut().context("missing metered batch")?;
            let cost = a
                .outstanding
                .get_mut(token)
                .context("unknown metered reservation")?;
            ensure!(
                batch.completed < u64::from(batch.limit.calls) && cost.units == batch.completed + 1,
                "no pending call"
            );
            if completed {
                batch.completed += 1;
            } else {
                cost.units -= 1;
                if cost.units == 0 {
                    a.outstanding.remove(token);
                    a.batch = None;
                }
            }
            receipt(
                tx,
                account,
                if completed { "response" } else { "unsent" },
                &serde_json::json!({"reservation":token,"held":a.outstanding.get(token)}),
            )
        })
    }
}

#[cfg(test)]
mod tests;
