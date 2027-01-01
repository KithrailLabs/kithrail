//! Single, explicitly enrolled publisher. Every stage is resumable at a
//! deterministic candidate ref. No force pushes, auto-merge or bypass calls.
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use kithrail_core::*;
use kithrail_project::{ChangeSet, git_hash};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
mod github;
pub use github::*;

/// A repository ID survives a GitHub visibility change. Older enrollments
/// carry no approval to publish to a public or organization-wide audience.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    #[default]
    Private,
    Internal,
    Public,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protection {
    pub repository_id: u64,
    #[serde(default)]
    pub visibility: Visibility,
    pub remote: String,
    pub branch: String,
    /// Exact GitHub check name -> GitHub App ID. A matching label from a
    /// different producer is not evidence.
    pub checks: Map<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub app_id: u64,
    pub installation_id: u64,
    pub repositories: Map<Protection>,
    pub project: Id,
    pub node: Id,
    pub expires: u64,
}
/// A discovery request has no authority to publish. It only identifies
/// which local App key to use and when the proposed enrollment would expire.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discovery {
    pub app_id: u64,
    pub installation_id: u64,
    pub expires: u64,
}

impl Discovery {
    fn check(&self, node: &str, v: &View, p: &Policy) -> Result<()> {
        ensure!(
            self.expires > now()
                && self.app_id > 0
                && self.installation_id > 0
                && v.project == p.project
                && node == p.publisher
                && v.epoch == p.epoch,
            "no current publisher designation"
        );
        let grant = p.grant(node, now())?;
        ensure!(
            grant.maintain()
                && grant.trusted
                && !v.spec.repos.is_empty()
                && !v.spec.checks.is_empty()
                && v.spec.repos.len() <= 100,
            "missing designated publisher or mandatory checks"
        );
        Ok(())
    }
    pub fn alias(&self) -> String {
        format!("github/{}/{}", self.app_id, self.installation_id)
    }
}
impl From<&Enrollment> for Discovery {
    fn from(e: &Enrollment) -> Self {
        Self {
            app_id: e.app_id,
            installation_id: e.installation_id,
            expires: e.expires,
        }
    }
}

impl Enrollment {
    pub fn check(&self, node: &str, v: &View, p: &Policy) -> Result<()> {
        self.check_scope(node, v, p)?;
        ensure!(
            p.allow_publish && v.spec.publish && !v.paused,
            "no current publication authority"
        );
        Ok(())
    }
    /// Scope and identity checks are also required for a read-only inspection.
    pub fn check_scope(&self, node: &str, v: &View, p: &Policy) -> Result<()> {
        Discovery::from(self).check(node, v, p)?;
        ensure!(
            node == self.node && self.project == v.project,
            "no current publisher designation"
        );
        ensure!(
            self.repositories.len() == v.spec.repos.len(),
            "missing designated publisher or mandatory checks"
        );
        let mut ids = std::collections::BTreeSet::new();
        let mut origins = std::collections::BTreeSet::new();
        for r in &v.spec.repos {
            let rules = self
                .repositories
                .get(&r.name)
                .context("repository outside GitHub App scope")?;
            ensure!(
                ids.insert(rules.repository_id) && origins.insert(r.remote.to_ascii_lowercase()),
                "duplicate publication target"
            );
            ensure!(
                r.remote == rules.remote
                    && r.branch == rules.branch
                    && rules.repository_id > 0
                    && !rules.checks.is_empty()
                    && rules
                        .checks
                        .iter()
                        .all(|(context, id)| !context.trim().is_empty()
                            && context.len() <= 512
                            && !context.chars().any(char::is_control)
                            && *id != 0),
                "different remote or absent strict protection"
            );
        }
        Ok(())
    }
    pub fn alias(&self) -> String {
        Discovery::from(self).alias()
    }
}

pub fn authorize<'a>(
    e: &Enrollment,
    node: &str,
    v: &'a View,
    p: &Policy,
    candidate: &str,
    changes: &ChangeSet,
) -> Result<&'a Candidate> {
    e.check(node, v, p)?;
    let c = v.candidates.get(candidate).context("unknown change")?;
    ensure!(
        v.publishing().is_none_or(|current| current.id == candidate),
        "resolve the outstanding publication first"
    );
    let task = &v.tasks[&c.task];
    ensure!(
        v.state(task, now()) == State::Integration
            && v.winner(&c.task).is_some_and(|w| w.id == c.id)
            && c.gate(v.epoch, &v.spec) == Gate::Approved,
        "stale or unapproved change"
    );
    ensure!(
        c.changes == changes.repositories()
            && !c.changes.is_empty()
            && blake3::hash(&serde_json::to_vec(changes)?)
                .to_hex()
                .as_str()
                == c.artifact,
        "candidate artifact mismatch"
    );
    changes.validate(&v.spec, &c.task)?;
    for id in c.reviews.keys() {
        ensure!(
            p.grant(&v.agents[id].node, now())?.trusted,
            "review grant expired"
        );
    }
    ensure!(
        p.grant(c.validator.as_deref().context("missing validation")?, now())?
            .trusted,
        "validator grant expired"
    );
    Ok(c)
}

/// Only identifiers from an enrolled, completed check at the exact staged
/// head. Never copy a check's title, output or log into project guidance.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct FailedCheck {
    pub app_id: u64,
    pub run_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Waiting,
    Ready,
    CheckFailed(FailedCheck),
    Merged(Id),
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub enum Outcome {
    Pending,
    /// Every changed repository was inspected and none has merged.
    CheckFailed {
        stage: Stage,
        check: FailedCheck,
    },
    Complete(Vec<Receipt>),
}

#[async_trait]
pub trait Forge: Sync {
    /// Check repository identity, protection and the exact live base.
    async fn verify_base(&self, repo: &Repository) -> Result<()>;
    async fn stage(&self, repo: &Repository, c: &Candidate, changes: &ChangeSet) -> Result<Stage>;
    /// Re-establish the tree and base proof after restarting a publication.
    async fn verify_staged(
        &self,
        repo: &Repository,
        stage: &Stage,
        changes: &ChangeSet,
    ) -> Result<()>;
    async fn inspect(&self, repo: &Repository, c: &Candidate, stage: &Stage) -> Result<Status>;
    /// Independent, read-only proof of a previously failed pull's closure.
    /// A transport without an explicit closure check must retain the hold.
    async fn confirm_closed(
        &self,
        _repo: &Repository,
        _candidate: &Candidate,
        _stage: &Stage,
        _failure: &FailedPublication,
    ) -> Result<bool> {
        Ok(false)
    }
    async fn merge(&self, repo: &Repository, c: &Candidate, stage: &Stage) -> Result<Id>;
}
/// Invoked synchronously against the local durable state, both before staging
/// and immediately before each merge. A failed callback stops all new writes.
pub trait Journal: Sync {
    fn confirm(&self) -> Result<()>;
    fn record(&self, progress: &Stage) -> Result<()>;
}

pub async fn publish(
    forge: &impl Forge,
    guard: &impl Journal,
    v: &View,
    c: &Candidate,
    changes: &ChangeSet,
) -> Result<Outcome> {
    advance(forge, guard, v, c, changes, Mode::Publish).await
}

/// Reconcile only the exact stages in the durable journal. Never create a
/// branch, stage a change or issue a merge request, even if the forge
/// reports that every pending pull is ready. Use a read-only credential.
pub async fn read_receipts(
    forge: &impl Forge,
    guard: &impl Journal,
    v: &View,
    c: &Candidate,
    changes: &ChangeSet,
) -> Result<Outcome> {
    advance(forge, guard, v, c, changes, Mode::Observe).await
}

/// Inspect the entire original stage set, including unchanged dependencies.
/// Only the calling publisher may attest to this observation after a fresh
/// check of its local grant, the project policy and the replacement's votes.
pub async fn verify_closed_set(
    forge: &impl Forge,
    spec: &ProjectSpec,
    old: &Candidate,
    changes: &ChangeSet,
    failure: &FailedPublication,
) -> Result<bool> {
    changes.validate(spec, &old.task)?;
    ensure!(
        old.id == failure.candidate
            && old.spec == digest(spec)
            && old.artifact == digest(changes)
            && old.changes == changes.repositories()
            && old.staged.len() == old.changes.len()
            && old.staged.contains_key(&failure.repo)
            && digest(&old.staged) == failure.journal
            && old.staged.values().all(|stage| stage.merge.is_none()),
        "incomplete or changed failed publication"
    );
    for repo in spec.repos.iter().filter(|r| old.changes.contains(&r.name)) {
        let stage = old
            .staged
            .get(&repo.name)
            .context("missing original stage")?;
        ensure!(
            stage.repo == repo.name && stage.base == repo.revision,
            "changed staging basis"
        );
        if !forge.confirm_closed(repo, old, stage, failure).await? {
            return Ok(false);
        }
        forge.verify_staged(repo, stage, changes).await?;
    }
    for repo in &spec.repos {
        forge.verify_base(repo).await?;
    }
    Ok(true)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Publish,
    Observe,
}

async fn advance(
    forge: &impl Forge,
    guard: &impl Journal,
    v: &View,
    c: &Candidate,
    changes: &ChangeSet,
    mode: Mode,
) -> Result<Outcome> {
    guard.confirm()?;
    ensure!(
        c.gate(v.epoch, &v.spec) == Gate::Approved
            && v.spec.publish
            && !v.paused
            && !c.changes.is_empty(),
        "candidate unavailable"
    );
    changes.validate(&v.spec, &c.task)?;
    ensure!(
        c.changes == changes.repositories()
            && c.artifact
                == blake3::hash(&serde_json::to_vec(changes)?)
                    .to_hex()
                    .as_str(),
        "artifact mismatch"
    );
    ensure!(
        v.publishing().is_none_or(|current| current.id == c.id),
        "another publication is outstanding"
    );
    if mode == Mode::Observe && !c.changes.iter().all(|name| c.staged.contains_key(name)) {
        return Ok(Outcome::Pending);
    }
    for repo in v.spec.repos.iter().filter(|r| !c.changes.contains(&r.name)) {
        forge.verify_base(repo).await?;
    }
    let mut order = vec![];
    // ProjectSpec lists sources first. Stage all compatible consumers before
    // the first irreversible operation.
    for repo in v.spec.repos.iter().filter(|r| c.changes.contains(&r.name)) {
        let stage = if let Some(s) = c.staged.get(&repo.name) {
            ensure!(
                s.repo == repo.name && s.base == repo.revision && git_hash(&s.head) && s.pr > 0,
                "invalid stored stage"
            );
            forge.verify_staged(repo, s, changes).await?;
            s.clone()
        } else {
            ensure!(mode == Mode::Publish, "no authority to stage a change");
            guard.confirm()?;
            let s = forge.stage(repo, c, changes).await?;
            ensure!(
                s.repo == repo.name && s.base == repo.revision && git_hash(&s.head) && s.pr > 0,
                "invalid staging receipt"
            );
            guard.record(&s)?;
            s
        };
        order.push((repo, stage));
    }
    let mut waiting = false;
    let mut pending_predecessor = false;
    let mut failed = None;
    for (repo, stage) in &mut order {
        match forge.inspect(repo, c, stage).await? {
            Status::Waiting => {
                waiting = true;
                pending_predecessor = true;
            }
            Status::Ready => {
                ensure!(stage.merge.is_none(), "recorded merge is missing");
                if mode == Mode::Observe {
                    waiting = true;
                }
                pending_predecessor = true;
            }
            Status::CheckFailed(check) => {
                ensure!(stage.merge.is_none(), "recorded merge is missing");
                failed.get_or_insert_with(|| (stage.clone(), check));
                pending_predecessor = true;
            }
            Status::Merged(sha) => {
                ensure!(
                    git_hash(&sha) && stage.merge.as_ref().is_none_or(|m| m == &sha),
                    "remote merge does not match publication history"
                );
                ensure!(
                    !pending_predecessor,
                    "downstream repository merged out of order"
                );
                if stage.merge.is_none() {
                    // Persist a previously lost response immediately, even
                    // when a downstream check is waiting or has failed.
                    stage.merge = Some(sha);
                    if mode == Mode::Observe {
                        guard.confirm()?;
                    }
                    guard.record(stage)?;
                }
            }
        }
    }
    if waiting {
        return Ok(Outcome::Pending);
    }
    if let Some((stage, check)) = failed {
        // Receipt recovery is read-only. A partially published change must
        // keep its original journal and cannot start a new task generation.
        if mode == Mode::Observe || order.iter().any(|(_, s)| s.merge.is_some()) {
            return Ok(Outcome::Pending);
        }
        guard.confirm()?;
        return Ok(Outcome::CheckFailed { stage, check });
    }
    let mut receipts: Vec<Receipt> = vec![];
    for (repo, mut stage) in order {
        guard.confirm()?;
        // The acceptance evidence is for the combined snapshot, including
        // unchanged repositories and predecessors that have already merged.
        // Re-read their live refs before every irreversible operation.
        for related in v
            .spec
            .repos
            .iter()
            .filter(|r| stage.merge.is_none() && r.name != repo.name)
        {
            let mut expected = related.clone();
            if let Some(receipt) = receipts.iter().find(|s| s.repo == related.name) {
                expected.revision = receipt.merge.clone();
            }
            forge.verify_base(&expected).await?;
        }
        let merge = match forge.inspect(repo, c, &stage).await? {
            // A change during the merge pass needs a fresh inspection of
            // the entire journal, including any just-merged predecessors.
            Status::Waiting | Status::CheckFailed(_) => return Ok(Outcome::Pending),
            Status::Merged(sha) => sha,
            Status::Ready => {
                if mode == Mode::Observe {
                    return Ok(Outcome::Pending);
                }
                ensure!(
                    stage.merge.is_none(),
                    "previously merged pull request became unmerged"
                );
                guard.confirm()?;
                forge.merge(repo, c, &stage).await?
            }
        };
        ensure!(
            git_hash(&merge) && stage.merge.as_ref().is_none_or(|m| m == &merge),
            "remote merge does not match publication history"
        );
        if stage.merge.is_none() {
            stage.merge = Some(merge.clone());
            guard.record(&stage)?;
        }
        receipts.push(Receipt {
            repo: stage.repo,
            base: stage.base,
            head: stage.head,
            pr: stage.pr,
            merge,
        });
    }
    guard.confirm()?;
    Ok(Outcome::Complete(receipts))
}
