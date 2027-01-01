//! Device-local measurements. Only task-level resource figures are shared
//! with peers. No provider request, response, credential or endpoint is saved.
use super::*;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ModelUsage {
    pub agent: Id,
    pub activity: String,
    pub provider: String,
    pub model: String,
    pub calls: u64,
    pub failures: u64,
    pub interruptions: u64,
    pub unreported: u64,
    pub input: u64,
    pub output: u64,
    pub millis: u64,
    pub peak_mib: u64,
    pub updated: u64,
}
/// Totals from provider responses on this device. This is telemetry only.
/// A token count cannot settle a charge or authorize an invocation.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenTotals {
    pub calls: u64,
    pub unreported: u64,
    pub input: u64,
    pub output: u64,
    pub since: u64,
    pub updated: u64,
}
impl TokenTotals {
    fn add(&mut self, other: &Self) {
        self.calls = self.calls.saturating_add(other.calls);
        self.unreported = self.unreported.saturating_add(other.unreported);
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        if self.since == 0 || other.since < self.since {
            self.since = other.since;
        }
        self.updated = self.updated.max(other.updated);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountModel {
    pub provider: String,
    pub model: String,
    pub tokens: TokenTotals,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct AccountUsage {
    pub tokens: TokenTotals,
    pub models: Vec<AccountModel>,
}

impl Store {
    pub fn account_usage(&self, account: &str) -> Result<AccountUsage> {
        ensure!(valid_name(account), "invalid account alias");
        let db = self.db()?;
        let mut query = db.prepare("SELECT data FROM local WHERE id GLOB ?1")?;
        let mut rows = query.query([format!("account-usage/{account}/*")])?;
        let mut result = AccountUsage::default();
        while let Some(row) = rows.next()? {
            let model: AccountModel = load(row.get(0)?)?;
            result.tokens.add(&model.tokens);
            result.models.push(model);
        }
        result
            .models
            .sort_by(|a, b| (&a.provider, &a.model).cmp(&(&b.provider, &b.model)));
        Ok(result)
    }

    pub fn record_generation(&self, project: &str, sample: ModelUsage) -> Result<()> {
        self.record_dispatch(project, sample, None)
    }

    /// Capture the billing alias at dispatch. Project history cannot identify
    /// which account paid for a model after credentials or grants change.
    pub fn record_dispatch(
        &self,
        project: &str,
        sample: ModelUsage,
        account: Option<&str>,
    ) -> Result<()> {
        self.save_measurement(project, sample, account, None)
    }

    /// A sealed receipt can survive a crash between local storage and the
    /// project event. Store its usage, account binding and first profile together. Never
    /// replace a user edit or re-count a receipt on replay.
    pub fn record_introduction(
        &self,
        project: &str,
        sample: ModelUsage,
        account: &str,
        profile: &Profile,
        registry: &serde_json::Value,
    ) -> Result<()> {
        ensure!(
            valid_hash(&sample.agent) && profile.avatar.valid() && (1..=2).contains(&sample.calls),
            "invalid profile receipt"
        );
        self.save_measurement(project, sample, Some(account), Some((profile, registry)))
    }

    fn save_measurement(
        &self,
        project: &str,
        mut sample: ModelUsage,
        account: Option<&str>,
        profile: Option<(&Profile, &serde_json::Value)>,
    ) -> Result<()> {
        // Only a verified two-part introduction may account for two turns.
        let calls = if profile.is_some() { sample.calls } else { 1 };
        ensure!(
            valid_name(project)
                && valid_name(&sample.agent)
                && valid_name(&sample.provider)
                && !sample.model.is_empty()
                && sample.model.len() <= 160
                && sample.activity.len() <= 48
                && sample.failures <= 1
                && sample.interruptions <= 1
                && sample.unreported <= calls,
            "invalid measurement"
        );
        let mut db = self.db()?;
        let tx = db.transaction()?;
        if let Some((profile, registry)) = profile {
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES('agent-incarnations/v1',?1)",
                [bytes(registry)?],
            )?;
            let n = tx.execute(
                "INSERT OR IGNORE INTO local(id,data) VALUES(?1,?2)",
                params![format!("agent/{}", sample.agent), bytes(profile)?],
            )?;
            if n == 0 {
                tx.commit()?;
                return Ok(());
            }
        }
        if let Some(account) = account {
            ensure!(
                valid_name(account) && sample.provider != "local",
                "invalid account measurement"
            );
            let key = format!(
                "account-usage/{account}/{}",
                digest(&(&sample.provider, &sample.model))
            );
            let mut record: AccountModel = tx
                .query_row("SELECT data FROM local WHERE id=?1", [&key], |r| r.get(0))
                .optional()?
                .map(load)
                .transpose()?
                .unwrap_or_else(|| AccountModel {
                    provider: sample.provider.clone(),
                    model: sample.model.clone(),
                    tokens: TokenTotals::default(),
                });
            let at = now();
            record.tokens.add(&TokenTotals {
                calls,
                unreported: sample.unreported,
                input: sample.input,
                output: sample.output,
                since: at,
                updated: at,
            });
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
                params![key, bytes(&record)?],
            )?;
        }
        let row = tx
            .query_row(
                "SELECT data FROM model_usage WHERE project=?1 AND agent=?2 AND activity=?3",
                params![project, sample.agent, sample.activity],
                |r| r.get(0),
            )
            .optional()?;
        let old: ModelUsage = row.map(load).transpose()?.unwrap_or_default();
        sample.calls = old.calls.saturating_add(calls);
        sample.failures = old.failures.saturating_add(sample.failures);
        sample.interruptions = old.interruptions.saturating_add(sample.interruptions);
        sample.unreported = old.unreported.saturating_add(sample.unreported);
        sample.input = old.input.saturating_add(sample.input);
        sample.output = old.output.saturating_add(sample.output);
        sample.millis = old.millis.saturating_add(sample.millis);
        sample.peak_mib = old.peak_mib.max(sample.peak_mib);
        sample.updated = now();
        tx.execute(
            "INSERT OR REPLACE INTO model_usage(project,agent,activity,data) VALUES(?1,?2,?3,?4)",
            params![project, sample.agent, sample.activity, bytes(&sample)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn generation_stats(&self, project: &str) -> Result<Vec<ModelUsage>> {
        let db = self.db()?;
        let mut stmt =
            db.prepare("SELECT data FROM model_usage WHERE project=?1 ORDER BY agent,activity")?;
        let rows = stmt
            .query_map([project], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<Vec<u8>>>>()?;
        rows.into_iter().map(load).collect()
    }
}
