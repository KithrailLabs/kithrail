//! Account-local reservations. No account identifiers, costs, or credentials are replicated.
use super::*;
use rusqlite::TransactionBehavior;

pub enum SubscriberCheck {
    Inspect,
    Enroll,
    Assigned,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct Exposure {
    pub units: u64,
    pub micros: u64,
}
mod batch;
pub use batch::{BatchLimit, MeteredBatch};

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Allowance {
    pub capacity: u64,
    pub spent: u64,
    pub start: u64,
    pub reset: Option<u64>,
    pub reserve_percent: u8,
    pub emergency_percent: u8,
    pub estimated: bool,
    /// Local currency in millionths of USD. A nonzero cap alone never enables a route.
    pub cap_micros: u64,
    pub billed_micros: u64,
    pub outstanding: Map<Exposure>,
    /// A private work digest maps to the one unresolved included invocation.
    /// Models on the same account share this guard across process restarts.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub pending_work: Map<Id>,
    /// A single owner-authorized reservation may cover sequential requests.
    /// The money stays held until the owner confirms the final statement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch: Option<MeteredBatch>,
}
impl Default for Allowance {
    fn default() -> Self {
        Self {
            capacity: 0,
            spent: 0,
            start: 0,
            reset: None,
            reserve_percent: 20,
            emergency_percent: 5,
            estimated: true,
            cap_micros: 0,
            billed_micros: 0,
            outstanding: Map::new(),
            pending_work: Map::new(),
            batch: None,
        }
    }
}
impl Allowance {
    /// The device grant covers [start, reset). Only the owner can open a new
    /// window. A provider's reset does not renew a local allowance.
    pub fn in_window(&self, at: u64) -> bool {
        self.start <= at && self.reset.is_none_or(|end| at < end)
    }

    pub fn reserve_floor(&self, at: u64, urgent: bool) -> u64 {
        let percent =
            |n: u8| ((self.capacity as u128) * u128::from(n) / 100).min(u64::MAX as u128) as u64;
        let initial = percent(self.reserve_percent);
        let emergency = percent(self.emergency_percent);
        if urgent {
            return emergency;
        }
        if let Some(reset) = self.reset.filter(|v| *v > self.start && !self.estimated) {
            let last_quarter = (reset - self.start).div_ceil(4);
            let remaining = reset.saturating_sub(at).min(last_quarter);
            let release = u128::from(initial.saturating_sub(emergency)) * u128::from(remaining)
                / u128::from(last_quarter);
            emergency.saturating_add(release as u64)
        } else {
            initial
        }
    }
    pub fn available(&self, at: u64, urgent: bool) -> Exposure {
        if !self.in_window(at) {
            return Exposure::default();
        }
        let mut e = Exposure {
            units: self
                .capacity
                .saturating_sub(self.spent)
                .saturating_sub(self.reserve_floor(at, urgent)),
            micros: self.cap_micros.saturating_sub(self.billed_micros),
        };
        for h in self.outstanding.values() {
            e.units = e.units.saturating_sub(h.units);
            e.micros = e.micros.saturating_sub(h.micros)
        }
        e
    }
    pub fn hold(&mut self, token: Id, worst: Exposure, at: u64, urgent: bool) -> Result<()> {
        ensure!(
            valid_name(&token) && !self.outstanding.contains_key(&token),
            "duplicate reservation"
        );
        ensure!(worst.micros > 0 || worst.units > 0, "no enforceable bound");
        ensure!(self.in_window(at), "refresh allowance before reuse");
        // The funding check happens again inside the write transaction.
        // Never overlap metered work, even if the local account limit is
        // higher than the enforceable provider ceiling.
        ensure!(
            (worst.micros == 0 || self.outstanding.is_empty())
                && self.outstanding.values().all(|e| e.micros == 0),
            "reconcile pending charges before further dispatch"
        );
        let free = self.available(at, urgent);
        ensure!(
            worst.units <= free.units && worst.micros <= free.micros,
            "insufficient contribution allowance"
        );
        self.outstanding.insert(token, worst);
        Ok(())
    }
    pub fn settle(&mut self, token: &str, actual: &Exposure) -> Result<()> {
        let bound = self.outstanding.get(token).context("unknown reservation")?;
        ensure!(
            actual.micros <= bound.micros && actual.units <= bound.units,
            "exceeded authorization. Reconcile account before reuse"
        );
        if let Some(batch) = &self.batch {
            ensure!(
                actual.units >= batch.completed,
                "confirmed calls cannot be refunded"
            );
        }
        self.batch = None;
        self.outstanding.remove(token);
        self.pending_work.retain(|_, held| held != token);
        self.spent = self.spent.saturating_add(actual.units);
        self.billed_micros = self.billed_micros.saturating_add(actual.micros);
        Ok(())
    }
}
fn receipt(db: &Connection, account: &str, action: &str, detail: &impl Serialize) -> Result<()> {
    db.execute(
        "INSERT INTO billing_history(account,at,action,detail) VALUES(?1,?2,?3,?4)",
        params![account, i64::try_from(now())?, action, bytes(detail)?],
    )?;
    Ok(())
}

impl Store {
    /// Pin one opaque, device-keyed login label per dedicated CLI profile.
    /// An expired or withdrawn session may never replace another login.
    pub fn check_subscriber(
        &self,
        alias: &str,
        provider: &str,
        tag: &str,
        mode: SubscriberCheck,
    ) -> Result<()> {
        ensure!(
            (matches!(
                (provider, alias),
                ("codex", "codex-included") | ("claude", "claude-included")
            ) || (provider == "cursor"
                && valid_name(alias)
                && !matches!(alias, "codex-included" | "claude-included")))
                && valid_hash(tag),
            "invalid personal subscription identity"
        );
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if matches!(mode, SubscriberCheck::Assigned) {
            let grant = tx
                .query_row(
                    "SELECT data FROM local WHERE id=?1",
                    [format!("account-authorization/{alias}")],
                    |row| row.get(0),
                )
                .optional()?
                .map(load::<serde_json::Value>)
                .transpose()?;
            ensure!(
                grant.as_ref().is_some_and(|g| g["provider"] == provider),
                "subscription authority was withdrawn"
            );
        }
        let key = format!("provider-login/{alias}");
        if provider == "cursor" {
            // Multiple keys can draw from the same subscription. Comparing an
            // owner-only keyed commitment catches active duplicate aliases
            // without storing a plaintext provider identity.
            let other:bool=tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM local WHERE id GLOB 'provider-login/*' AND id!=?1 AND data=?2)",
                params![key,bytes(&tag)?], |row|row.get(0))?;
            ensure!(
                !other,
                "this Cursor user already has a shared allowance under another alias"
            );
        }
        let old = tx
            .query_row("SELECT data FROM local WHERE id=?1", [&key], |row| {
                row.get(0)
            })
            .optional()?
            .map(load::<Id>)
            .transpose()?;
        if let Some(previous) = old {
            ensure!(
                previous == tag,
                "provider login changed. Withdraw the previous subscription and approve this account separately"
            );
        } else if !matches!(mode, SubscriberCheck::Inspect) {
            ensure!(
                provider != "cursor" || !matches!(mode, SubscriberCheck::Assigned),
                "review the current Cursor account and reconnect these models before assigning work"
            );
            tx.execute(
                "INSERT INTO local(id,data) VALUES(?1,?2)",
                params![key, bytes(&tag)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn billing_history(
        &self,
        account: &str,
        before: Option<u64>,
    ) -> Result<Vec<serde_json::Value>> {
        ensure!(valid_name(account), "invalid account alias");
        let db = self.db()?;
        let mut query=db.prepare("SELECT id,at,action,detail FROM billing_history WHERE account=?1 AND id<?2 ORDER BY id DESC LIMIT 100")?;
        let mut rows = query.query(params![
            account,
            i64::try_from(before.unwrap_or(i64::MAX as u64))?
        ])?;
        let mut result = vec![];
        while let Some(row) = rows.next()? {
            let details: serde_json::Value = load(row.get(3)?)?;
            result.push(
                serde_json::json!({"id":row.get::<_,i64>(0)?,"at":row.get::<_,i64>(1)?,
                "action":row.get::<_,String>(2)?,"details":details}),
            );
        }
        Ok(result)
    }
    pub fn allowance(&self, account: &str) -> Result<Allowance> {
        Ok(self
            .local(&format!("ledger/{account}"))?
            .unwrap_or_default())
    }
    fn change_ledger(
        &self,
        account: &str,
        f: impl FnOnce(&mut Allowance, &Connection) -> Result<()>,
    ) -> Result<Allowance> {
        ensure!(valid_name(account), "invalid account alias");
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let key = format!("ledger/{account}");
        let mut a: Allowance = tx
            .query_row("SELECT data FROM local WHERE id=?1", [&key], |r| r.get(0))
            .optional()?
            .map(load)
            .transpose()?
            .unwrap_or_default();
        f(&mut a, &tx)?;
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
            params![key, bytes(&a)?],
        )?;
        tx.commit()?;
        Ok(a)
    }
    pub fn configure_allowance(&self, account: &str, new: Allowance) -> Result<Allowance> {
        self.replace_allowance(account, new, |_| Ok(()))
    }
    /// An interrupted enrollment must never leave just one of the grants,
    /// payment policy and account ledger changed.
    pub fn configure_account(
        &self,
        account: &str,
        new: Allowance,
        authorization: &impl Serialize,
        settings: &impl Serialize,
    ) -> Result<Allowance> {
        self.configure_account_and_registry(account, new, authorization, settings, None)
    }
    /// Account changes and worker generations must commit together. A crash
    /// cannot attach a new credential grant to an older technical history.
    pub fn configure_account_and_registry(
        &self,
        account: &str,
        new: Allowance,
        authorization: &impl Serialize,
        settings: &impl Serialize,
        registry: Option<&serde_json::Value>,
    ) -> Result<Allowance> {
        self.replace_allowance(account, new, |tx| {
            if let Some(value) = registry {
                tx.execute(
                    "INSERT OR REPLACE INTO local(id,data) VALUES('agent-incarnations/v1',?1)",
                    [bytes(value)?],
                )?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
                params![
                    format!("account-authorization/{account}"),
                    bytes(authorization)?
                ],
            )?;
            receipt(tx, account, "authorize", authorization)?;
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES('settings',?1)",
                params![bytes(settings)?],
            )?;
            Ok(())
        })
    }
    fn replace_allowance(
        &self,
        account: &str,
        mut new: Allowance,
        save: impl FnOnce(&Connection) -> Result<()>,
    ) -> Result<Allowance> {
        ensure!(
            new.reset.is_none_or(|end| end > new.start)
                && new.reserve_percent <= 100
                && new.emergency_percent <= new.reserve_percent
                && new.outstanding.is_empty()
                && new.pending_work.is_empty()
                && new.batch.is_none(),
            "invalid policy"
        );
        self.change_ledger(account, |a, tx| {
            ensure!(
                a.batch.is_none(),
                "settle the metered reservation before changing the allowance"
            );
            save(tx)?;
            receipt(tx, account, "allowance", &new)?;
            // Editing a limit may never refund settled or unresolved charges.
            new.outstanding = std::mem::take(&mut a.outstanding);
            new.pending_work = std::mem::take(&mut a.pending_work);
            if a.reset.is_none_or(|r| r > now() || new.start < r) {
                new.spent = new.spent.max(a.spent);
                new.billed_micros = new.billed_micros.max(a.billed_micros);
            }
            *a = new;
            Ok(())
        })
    }
    pub fn reserve(
        &self,
        account: &str,
        token: Id,
        worst: Exposure,
        urgent: bool,
    ) -> Result<Allowance> {
        self.reserve_for(account, token, worst, urgent, None)
    }
    /// Check the pending invocation and create its hold in one transaction.
    /// Always use a fresh reservation ID so a prior statement cannot settle
    /// another attempt at the same work.
    pub fn reserve_for(
        &self,
        account: &str,
        token: Id,
        worst: Exposure,
        urgent: bool,
        work: Option<Id>,
    ) -> Result<Allowance> {
        self.reserve_for_with_minimum(account, token, worst, urgent, work, 1)
    }
    /// Admit one call only when the remaining included work could still
    /// finish. Check the shared balance and create the hold in the same
    /// transaction. Later calls still need their own admission and receipt.
    pub fn reserve_for_with_minimum(
        &self,
        account: &str,
        token: Id,
        worst: Exposure,
        urgent: bool,
        work: Option<Id>,
        minimum: u64,
    ) -> Result<Allowance> {
        self.change_ledger(account, |a, tx| {
            let at = now();
            ensure!(minimum > 0, "empty call requirement");
            if minimum > 1 {
                ensure!(
                    work.is_some() && a.available(at, urgent).units >= minimum,
                    "not enough included calls to finish this review"
                );
            }
            if let Some(key) = work {
                ensure!(
                    valid_hash(&key) && worst.units == 1 && worst.micros == 0,
                    "invalid included work reservation"
                );
                ensure!(
                    !a.pending_work.contains_key(&key),
                    "included request awaits reconciliation"
                );
                a.pending_work.insert(key, token.clone());
            }
            receipt(
                tx,
                account,
                "reserve",
                &serde_json::json!({"reservation":token,"maximum":worst,"urgent":urgent}),
            )?;
            a.hold(token, worst, at, urgent)
        })
    }
    /// A complete but malformed review has consumed an evidence attempt.
    /// Only retire the replay marker for that exact invocation. Its original
    /// maximum stays reserved until a separate billing reconciliation.
    pub fn acknowledge_review_format(&self, account: &str, work: &str, token: &str) -> Result<()> {
        self.change_ledger(account, |a, tx| {
            // The owner can settle between dispatch and saving the review.
            // A late acknowledgement must never release a newer request.
            if !a.outstanding.contains_key(token) {
                return Ok(());
            }
            ensure!(
                a.pending_work.get(work).is_some_and(|id| id == token)
                    && a.outstanding[token].units == 1
                    && a.outstanding[token].micros == 0,
                "review reservation changed"
            );
            a.pending_work.remove(work);
            receipt(
                tx,
                account,
                "review-format",
                &serde_json::json!({"reservation":token}),
            )
        })?;
        Ok(())
    }
    pub fn settle(&self, account: &str, token: &str, actual: &Exposure) -> Result<Allowance> {
        self.change_ledger(account, |a, tx| {
            a.settle(token, actual)?;
            receipt(
                tx,
                account,
                "settle",
                &serde_json::json!({"reservation":token,"actual":actual}),
            )
        })
    }
}

impl Store {
    pub fn allowances(&self) -> Result<Map<Allowance>> {
        let db = self.db()?;
        let mut query =
            db.prepare("SELECT substr(id,8),data FROM local WHERE id GLOB 'ledger/*' ORDER BY id")?;
        let mut values = Map::new();
        for row in query.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })? {
            let (account, data) = row?;
            values.insert(account, load(data)?);
        }
        Ok(values)
    }
    pub fn withdraw_account(&self, account: &str, settings: &impl Serialize) -> Result<()> {
        self.withdraw_account_and_registry(account, settings, None)
    }
    pub fn withdraw_account_and_registry(
        &self,
        account: &str,
        settings: &impl Serialize,
        registry: Option<&serde_json::Value>,
    ) -> Result<()> {
        ensure!(valid_name(account), "invalid account alias");
        let mut db = self.db()?;
        let tx = db.transaction()?;
        if let Some(value) = registry {
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES('agent-incarnations/v1',?1)",
                [bytes(value)?],
            )?;
        }
        tx.execute(
            "DELETE FROM local WHERE id=?1",
            [format!("account-authorization/{account}")],
        )?;
        tx.execute(
            "DELETE FROM local WHERE id=?1",
            [format!("limits/account/{account}")],
        )?;
        tx.execute(
            "DELETE FROM local WHERE id=?1",
            [format!("provider-login/{account}")],
        )?;
        receipt(&tx, account, "withdraw", &())?;
        tx.execute(
            "INSERT OR REPLACE INTO local(id,data) VALUES('settings',?1)",
            [bytes(settings)?],
        )?;
        tx.commit()?;
        Ok(())
    }
}
