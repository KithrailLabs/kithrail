//! A commissioned study binds one new six-case comparison to one request.
//! Core never talks to a chain. A signed observation cannot authorize a
//! download, change a model rating, pay anyone or disable a safety hold.
use super::*;

mod consent;
mod target;
pub(in crate::trials) use consent::update_grants;
#[cfg(test)]
mod tests;

const OBSERVATION: &str = "kithrail/benchmark-observation/v1";
const WINDOW: u64 = 3600;
const SEEN: &str = "private-study/challenges/v1";

fn slot(project: &str) -> String {
    format!("private-study/live/{}", digest(&project))
}
fn preview(project: &str) -> String {
    format!("private-study/preview/{}", digest(&project))
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkMode {
    Volunteer,
    Reward,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkRequest {
    version: u16,
    challenge: Id,
    authorized_at: u64,
    expires_at: u64,
    key: TrialKey,
    licenses: Vec<ModelLicense>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum BenchmarkAction {
    /// Only proposals with an exact, fixed-format citation may be previewed.
    Authorize {
        project: Id,
        objective: Id,
        request: Box<BenchmarkRequest>,
        pin: Box<Pin>,
        mode: BenchmarkMode,
        approve: Option<Id>,
    },
    Targets {
        project: Id,
    },
    Status {
        project: Id,
    },
    Cancel {
        project: Id,
        challenge: Id,
    },
    Export {
        project: Id,
        challenge: Id,
        acknowledge_private: bool,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkObservation {
    version: u16,
    observer: Id,
    brief: ObjectiveBrief,
    challenge: Id,
    issued_at: u64,
    #[serde(deserialize_with = "Option::deserialize")]
    registration: Option<Id>,
    key: TrialKey,
    object: Id,
    at: u64,
    started_at: u64,
    score: Score,
    incumbent: u8,
    runtime: String,
    arch: String,
    threads: u8,
    model_arch: String,
    tensor_kinds: BTreeSet<u32>,
    context: u32,
    ram_mib: u32,
    licenses: Vec<(String, Id)>,
}

impl BenchmarkObservation {
    /// Verify the typed daemon reply again before writing a private file.
    pub fn summary(signed: &Signed<Self>, challenge: &str) -> Result<Value> {
        let value = &signed.value;
        signed.verify(OBSERVATION, &value.observer)?;
        ensure!(
            value.version == 1
                && value.challenge == challenge
                && valid_hash(challenge)
                && value.brief.operators.contains_key(&value.observer)
                && value.score.cases.is_some()
                && value.started_at <= value.at
                && value.at <= value.issued_at,
            "unexpected signed comparison"
        );
        Ok(json!({"observer":value.observer,"scope":value.brief.scope,
            "objective":value.brief.objective,"report":value.object,"at":value.at,
            "volunteer":value.registration.is_none(),"payment_authorized":false}))
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Consent {
    project: Id,
    objective: Id,
    brief: ObjectiveBrief,
    mode: BenchmarkMode,
    request: BenchmarkRequest,
    pin: Pin,
    grant: Id,
    // Registration commitment and a device-only grant incarnation.
    enrollment: Option<(Id, Id)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    consent: Consent,
    approved_at: u64,
    max_download: u64,
    result: Option<ResultRef>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultRef {
    started_at: u64,
    object: Id,
    issued_at: Option<u64>,
}

/// A local-only capability. Never deserialized from a request or peer.
#[derive(Clone)]
pub(in crate::trials) struct Job {
    pub pin: Pin,
    pub skill: Skill,
    pub incumbent: u8,
    pub challenge: Id,
    pub max_download: u64,
}

pub(in crate::trials) struct Started {
    challenge: Id,
    project: Id,
    at: u64,
    prior: BTreeSet<Id>,
}

impl Record {
    fn pending(&self) -> bool {
        self.result.is_none() && now() < self.consent.request.expires_at
    }
    fn summary(&self) -> Value {
        let req = &self.consent.request;
        json!({"project":self.consent.project,"objective":self.consent.objective,
            "challenge":req.challenge,"mode":self.consent.mode,"key":req.key,
            "approved_at":self.approved_at,"expires_at":req.expires_at,"max_download":self.max_download,
            "object":self.result.as_ref().map(|r| &r.object),
            "expired":now()>=req.expires_at,"payment_authorized":false})
    }
}

fn load(db: &Store, project: &str) -> Result<Option<Record>> {
    Ok(db.local::<Option<Record>>(&slot(project))?.flatten())
}

impl Runtime {
    /// Resolve the latest live, typed seat for this device. A legacy note,
    /// replacement, retraction or unresolved transfer is not a valid result.
    fn study_report(&self, v: &View, consent: &Consent, result: &ResultRef) -> Result<Report> {
        let observer = self.db.identity().id();
        let group = consent
            .brief
            .operators
            .get(&observer)
            .context("not an evaluator")?;
        let matrix = self.comparisons(v)?;
        let (object, report) = matrix
            .rows
            .get(&consent.request.key)
            .and_then(|row| row.get(group))
            .context("current comparison unavailable")?;
        let conditions = report.conditions.as_ref().context("legacy report")?;
        ensure!(
            !matrix.truncated
                && object == &result.object
                && v.trials
                    .get(object)
                    .is_some_and(|item| { item.withdrawal.is_none() && item.resolution.is_none() })
                && report.node == observer
                && report.pin == consent.pin
                && report.score.cases.is_some()
                && report.at >= result.started_at
                && report.at <= now()
                && report.at < consent.request.expires_at
                && report.score.millis <= (report.at - result.started_at + 1) * 1000
                && conditions.licenses.iter().map(|c| c.2).eq(consent
                    .request
                    .licenses
                    .iter()
                    .copied()),
            "the evaluation was withdrawn, superseded or does not match its approval"
        );
        Ok(report.clone())
    }

    fn export_study(&self, project: &str, challenge: &str) -> Result<Value> {
        let guard = self.db.preserve();
        let records = self.db.record_ids(project)?;
        let mut record = self.current_study(project, challenge)?;
        let consent = &record.consent;
        let v = self.access(project)?;
        let result = record
            .result
            .as_mut()
            .context("waiting for a new local trial")?;
        let report = self.study_report(&v, consent, result)?;
        let c = report.conditions.context("missing trial conditions")?;
        let value = BenchmarkObservation {
            version: 1,
            observer: report.node,
            brief: consent.brief.clone(),
            challenge: challenge.into(),
            issued_at: *result.issued_at.get_or_insert_with(now),
            registration: consent.enrollment.as_ref().map(|(id, _)| id.clone()),
            key: consent.request.key.clone(),
            object: result.object.clone(),
            at: report.at,
            started_at: result.started_at,
            score: report.score,
            incumbent: report.incumbent,
            runtime: c.runtime,
            arch: c.arch,
            threads: c.threads,
            model_arch: c.model_arch,
            tensor_kinds: c.tensor_kinds,
            context: c.context,
            ram_mib: c.ram_mib,
            licenses: c
                .licenses
                .iter()
                .map(|entry| (entry.2.id().to_owned(), digest(entry)))
                .collect(),
        };
        ensure!(
            value.issued_at <= now()
                && now() < consent.request.expires_at
                && records == self.db.record_ids(project)?
                && self.db.pending(project)? == 0,
            "comparison scope changed while checking evidence"
        );
        let signed = self.db.identity().sign(OBSERVATION, value);
        BenchmarkObservation::summary(&signed, challenge)?;
        drop(guard);
        self.db.set_local(&slot(project), &record)?;
        Ok(serde_json::to_value(signed)?)
    }
}
