//! Opt-in experiments on the originating device only. A project event can
//! neither turn this on nor choose a publisher, executable, URL or test.
use super::*;
use kithrail_inference::{
    WorkerConfig,
    ollama::{
        Candidate as Weight,
        hub::{self, Proof},
    },
};
use kithrail_scheduler::Fit;
use std::collections::BTreeSet;
mod probes;
#[cfg(test)]
mod qualification;
mod reports;
mod retest;
pub use retest::LocalRetest;
mod review_gate;
pub(crate) use review_gate::ReviewRestrictions;
mod screening;
pub use reports::study::{BenchmarkAction, BenchmarkMode, BenchmarkObservation, BenchmarkRequest};
mod selection;
pub(crate) mod team;
mod worker;
use probes::{Score, Scores, Skill};
use selection::Next;

pub(super) const GRANTS: &str = "model-trials/grants/v1";
const MIB: u64 = 1 << 20;
const COOLDOWN: u64 = 6 * 3600;
const WEEK: u64 = 7 * 24 * 3600;
const MAX_SEEN: usize = 128;
const IDLE: u64 = 600;

/// A retag, a different specialty or a local cache hit cannot remove
/// an outstanding warning about the same bytes. The dashboard projects
/// these reasons onto the local catalog without sending the whole index.
#[derive(Default)]
pub(crate) struct ModelHolds {
    warnings: BTreeSet<Id>,
    private_warnings: BTreeSet<Id>,
    pending: BTreeSet<Id>,
    truncated: bool,
}
impl ModelHolds {
    pub(crate) fn reason(&self, weights: &str) -> Option<&'static str> {
        if self.warnings.contains(weights) {
            Some("Unsafe approval reported. Automatic recommendations are suspended.")
        } else if self.private_warnings.contains(weights) {
            Some(
                "This computer recorded an unsafe review. A fresh passing review benchmark is required for automatic selection.",
            )
        } else if self.truncated {
            Some("Evidence scan incomplete. Automatic recommendations are suspended.")
        } else if self.pending.contains(weights) {
            Some("Waiting for authenticated comparison files.")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrialPolicy {
    pub publishers: BTreeSet<String>,
    /// Cumulative per-project allowance, never reset by editing the policy.
    pub budget_mib: u32,
    pub max_file_mib: u32,
    pub keep: u8,
    pub auto_connect: bool,
    #[serde(default)]
    pub explore: bool,
    #[serde(default)]
    pub share_reports: bool,
    #[serde(default)]
    pub try_reports: bool,
}
impl TrialPolicy {
    fn check(&self) -> Result<()> {
        ensure!(
            (1..=6).contains(&self.publishers.len())
                && self.publishers.iter().all(|p| hub::publisher(p)),
            "Enter one to six exact public publisher names"
        );
        ensure!(
            (64..=65_536).contains(&self.budget_mib)
                && (64..=16_384).contains(&self.max_file_mib)
                && self.max_file_mib <= self.budget_mib
                && (1..=8).contains(&self.keep),
            "Choose a file limit up to 16 GiB, a total up to 64 GiB and up to eight new models"
        );
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Grant {
    scope: Id,
    policy: TrialPolicy,
}

pub(super) fn grants(db: &Store) -> Result<Map<Grant>> {
    Ok(db.local(GRANTS)?.unwrap_or_default())
}
fn ledger(project: &str) -> String {
    format!("model-trials/usage/{project}")
}
fn proof_key(hash: &str) -> String {
    format!("model-trials/weight/{hash}")
}

pub(super) fn provenance(db: &Store, weight: &Weight) -> Result<Proof> {
    let value: Proof = db
        .local(&proof_key(&weight.model.sha256))?
        .context("Missing signed local model provenance")?;
    value.verify(weight)?;
    Ok(value)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ResultRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conditions: Option<reports::Conditions>,
    at: u64,
    skill: Skill,
    source: String,
    file: String,
    sha256: String,
    licenses: Vec<(String, String, ModelLicense)>,
    incumbent: u8,
    score: Option<Score>,
    retained: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct History {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_study: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    study_transfer: Option<Id>,
    reserved_bytes: u64,
    kept: Vec<Id>,
    seen: BTreeSet<Id>,
    recent: Vec<ResultRow>,
    skipped: Vec<String>,
    next_scan: u64,
    #[serde(default)]
    next_explore: u64,
    // Old histories and the first weekly slot prefer independent referrals.
    #[serde(default)]
    prefer_recent: bool,
    next_check: u64,
    message: String,
}
impl History {
    // Automatic discovery skips both project reservations and weights
    // already known on this device, even under another name or project.
    fn automatic_exclusions(&self, models: &[kithrail_inference::Model]) -> BTreeSet<Id> {
        self.seen
            .iter()
            .chain(models.iter().map(|model| &model.sha256))
            .cloned()
            .collect()
    }

    fn available(&self, policy: &TrialPolicy) -> u64 {
        (u64::from(policy.budget_mib) * MIB)
            .saturating_sub(self.reserved_bytes)
            .min(u64::from(policy.max_file_mib) * MIB)
    }
    fn hold(&self, policy: &TrialPolicy) -> Option<&'static str> {
        if self.kept.len() >= usize::from(policy.keep) {
            Some("The limit for new models has been reached")
        } else if self.available(policy) < MIB {
            Some("The download allowance is exhausted")
        } else if self.seen.len() >= MAX_SEEN {
            Some("Review this project's trial history before further downloads")
        } else {
            None
        }
    }
    fn reserve(
        &mut self,
        policy: &TrialPolicy,
        proof: &Proof,
        skill: Skill,
        incumbent: u8,
    ) -> Result<()> {
        policy.check()?;
        ensure!(
            self.hold(policy).is_none()
                && !proof.chain.is_empty()
                && valid_hash(&proof.sha256)
                && (MIB..=self.available(policy)).contains(&proof.bytes)
                && self.seen.insert(proof.sha256.clone()),
            "Already tested or outside the model trial allowance"
        );
        self.reserved_bytes += proof.bytes;
        self.record(proof, skill, incumbent);
        self.message =
            "Trial interrupted after the transfer was reserved. The allowance remains counted."
                .into();
        Ok(())
    }
    fn record(&mut self, proof: &Proof, skill: Skill, incumbent: u8) {
        self.recent.insert(
            0,
            ResultRow {
                conditions: None,
                at: now(),
                skill,
                source: proof.chain[0].repository.clone(),
                file: proof.file.clone(),
                sha256: proof.sha256.clone(),
                licenses: proof
                    .chain
                    .iter()
                    .map(|t| (t.repository.clone(), t.revision.clone(), t.license))
                    .collect(),
                incumbent,
                score: None,
                retained: false,
            },
        );
        self.recent.truncate(12);
    }
}

fn scope(view: &View, s: &Settings) -> Id {
    // Follow verified publications, but never carry approval over a policy,
    // license or local project enrollment change.
    digest(&(
        "local-discovery/v1",
        &view.project,
        view.epoch,
        s.license_revision(),
        s.projects
            .get(&view.project)
            .map(|a| (&a.spec, &a.roots, a.replicated_input)),
        view.spec.model_licenses(),
    ))
}
fn revision(view: &View, s: &Settings, grant: Option<&Grant>) -> Id {
    digest(&("trial-consent/v2", scope(view, s), grant))
}
// The original sharing grant did not cover CPU architecture, license
// provenance or per-case results. Only sharing nodes need new consent.
fn grant_scope(view: &View, s: &Settings, policy: &TrialPolicy) -> Id {
    let previous = scope(view, s);
    if policy.share_reports {
        digest(&("trial-conditions/v2", previous))
    } else {
        previous
    }
}
fn allowed(view: &View, s: &Settings) -> ModelLicenses {
    ModelLicenses(
        s.allowed_model_licenses
            .0
            .intersection(&view.spec.model_licenses().0)
            .copied()
            .collect(),
    )
}

impl Inner {
    pub(super) fn trial_hold(&self) -> Option<&'static str> {
        let policy = &self.settings.contribution;
        let at = now();
        // A paused contributor must see the owner's hold even before
        // the first sample. The contribution policy checks that first.
        if policy.enabled && !self.fresh_reading(at) {
            return Some(physical::WAITING_FOR_READING);
        }
        policy
            .blocked(&self.health, at, true)
            .or_else(|| {
                (self.health.on_ac != Some(true)).then_some("Model trials require AC power")
            })
            .or_else(|| {
                (!policy.headless && self.health.idle_secs.unwrap_or(0) < IDLE)
                    .then_some("Waiting for ten idle minutes")
            })
            .or_else(|| (!self.jobs.is_empty()).then_some("Giving project work priority"))
    }
}

impl Runtime {
    pub(super) fn apply_trial_scores(&self, hash: &str, fit: &mut Fit) -> Result<()> {
        if let Some(scores) = self.db.local::<Scores>(&probes::key(hash))? {
            for (skill, score) in scores {
                skill.adjust(fit, score.prior());
            }
        }
        Ok(())
    }

    fn trial_access(&self, v: &View, s: &Settings) -> Result<()> {
        s.require_current_installation()?;
        ensure!(
            s.projects.get(&v.project).is_some_and(|a| a.covers(v))
                && v.spec.allowed_providers.contains("local"),
            "Connect this project to local inference first"
        );
        self.db
            .charter(&v.project)?
            .current()
            .execution_grant(&self.db.identity().id(), now())?;
        ensure!(
            !allowed(v, s).0.is_empty(),
            "No model licenses are allowed by both policies"
        );
        ensure!(
            s.bindings
                .values()
                .any(|b| matches!(b.endpoint, Endpoint::Local { .. })
                    && workflow::permitted(s, v, b)),
            "Connect a local model for comparison first"
        );
        Ok(())
    }
    pub(super) fn trial_terms(&self, name: &str) -> Result<Value> {
        let models = ollama::LocalModels::read(&self.db)?;
        let candidate = models
            .imports
            .get(name)
            .context("No such imported weight")?
            .candidate();
        Ok(json!(provenance(&self.db, candidate)?))
    }

    pub(super) fn trial_report(&self, v: &View, s: &Settings) -> Result<Value> {
        let local = ollama::LocalModels::read(&self.db)?;
        Ok(self.trial_summary(v, s, &local.models)?.0)
    }

    pub(super) fn trial_summary(
        &self,
        v: &View,
        s: &Settings,
        models: &[kithrail_inference::Model],
    ) -> Result<(Value, ModelHolds)> {
        let all = grants(&self.db)?;
        let grant = all.get(&v.project);
        let h: History = self.db.local(&ledger(&v.project))?.unwrap_or_default();
        let stale = grant.is_some_and(|g| g.scope != grant_scope(v, s, &g.policy));
        let problem = self.trial_access(v, s).err().map(|e| e.to_string());
        let blocked = grant.and_then(|g| {
            if stale {
                return Some(
                    "Review changes to project access, licenses or shared trial details".to_owned(),
                );
            }
            if let Some(msg) = &problem {
                return Some(msg.clone());
            }
            if let Some(hold) = h.hold(&g.policy) {
                return Some(hold.into());
            }
            let state = self.state.lock();
            if !state.focus.policy.projects.includes(&v.project) {
                return Some("Project outside current focus".into());
            }
            if v.paused {
                return Some("Project paused".into());
            }
            state.trial_hold().map(str::to_owned)
        });
        let (summary, holds) = self.trial_digest(v, s, grant.map(|g| &g.policy), &h, models)?;
        let retest = self.retest_with_holds(v, s, &holds)?;
        Ok((
            json!({"expected":revision(v,s,grant),"policy":grant.map(|g|&g.policy),"problem":problem,"retest":retest,
            "reports":summary["reports"],"panels":summary["panels"],"panel_count":summary["total"],
            "truncated":summary["truncated"],"blocked":blocked,"stale":stale,"history":{"message":h.message,"kept":h.kept,
            "recent":h.recent,"skipped":h.skipped,"next_scan":h.next_scan,"next_explore":h.next_explore,
            "reserved_bytes":h.reserved_bytes,"tested":h.seen.len()}}),
            holds,
        ))
    }

    pub(super) fn set_trials(
        &self,
        p: &str,
        expected: &str,
        policy: Option<TrialPolicy>,
    ) -> Result<Value> {
        let _serial = self.reward_gate.lock();
        let view = self.access(p)?;
        let mut all;
        let settings = {
            let state = self.state.lock();
            let s = &state.settings;
            all = grants(&self.db)?;
            ensure!(
                revision(&view, s, all.get(p)) == expected,
                "Model trial settings changed. Review the latest policy first."
            );
            if let Some(policy) = policy {
                policy.check()?;
                self.trial_access(&view, s)?;
                if policy.share_reports {
                    ensure!(
                        self.db
                            .charter(p)?
                            .current()
                            .evaluator(&self.db.identity().id(), now())
                            .is_some(),
                        "Sharing requires a trusted execution node with independent evaluation access"
                    );
                }
                all.insert(
                    p.to_owned(),
                    Grant {
                        scope: grant_scope(&view, s, &policy),
                        policy,
                    },
                );
            } else {
                all.remove(p);
            }
            reports::study::update_grants(&self.db, p, &all)?;
            state.interrupt_trial(Some(p));
            s.clone()
        };
        self.bump("");
        self.trial_report(&view, &settings)
    }
}
#[cfg(test)]
mod tests;
