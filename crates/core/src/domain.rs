use crate::{IntakeSettings, Issue, Suggestion, digest, valid_hash, valid_name};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub type Id = String;
pub type Map<T> = BTreeMap<Id, T>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub id: Id,
    pub encryption: Id,
    pub endpoint: Id,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Owner,
    Maintainer,
    Contributor,
    Executor,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Grant {
    pub device: Device,
    pub role: Role,
    pub expires: u64,
    /// Contribute signed checks and decisions eligible for publication.
    pub trusted: bool,
}

impl Grant {
    /// A project membership alone never enables automated execution. The
    /// device owner must also grant the particular model, paths and tools.
    pub fn can_execute(&self) -> bool {
        matches!(self.role, Role::Owner | Role::Maintainer | Role::Executor)
    }
    pub fn maintain(&self) -> bool {
        matches!(self.role, Role::Owner | Role::Maintainer)
    }
    pub fn active(&self, at: u64) -> bool {
        self.expires == 0 || self.expires > at
    }
}

/// The owner attests control groups using project-scoped opaque IDs.
/// Unknown operators cannot occupy independent seats on a public project.
/// Wallets, funding and balances have no representation in this type.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewRoster {
    pub operators: Map<Id>,
    pub excluded: BTreeSet<Id>,
}

impl ReviewRoster {
    pub fn check(&self, grants: &Map<Grant>) -> Result<()> {
        ensure!(
            self.operators
                .iter()
                .all(|(id, group)| grants.contains_key(id) && valid_hash(group))
                && self
                    .excluded
                    .iter()
                    .all(|id| self.operators.values().any(|g| g == id)),
            "choose a current member for each operator and exclude only known groups"
        );
        Ok(())
    }
    pub fn prune(&mut self, grants: &Map<Grant>) {
        self.operators.retain(|id, _| grants.contains_key(id));
        self.excluded
            .retain(|group| self.operators.values().any(|g| g == group));
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    pub version: u16,
    pub project: Id,
    pub owner: Id,
    pub publisher: Id,
    pub epoch: u64,
    pub previous: Id,
    pub issued: u64,
    pub grants: Map<Grant>,
    /// Last accepted heads in the previous epoch. Earlier unobserved drafts remain local.
    pub history: Vec<Id>,
    pub key_digest: Id,
    pub allow_publish: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_reviews: Option<ReviewRoster>,
}

impl Policy {
    pub const MAX_GRANTS: usize = 256;

    /// In operator mode the validator and every reviewer must be able to
    /// distinguish their operator from all authors, including helpers.
    /// A conflict excludes voting, but does not erase authorship.
    pub fn author_identified(&self, node: &str) -> bool {
        self.public_reviews
            .as_ref()
            .is_none_or(|roster| roster.operators.contains_key(node))
    }

    pub fn grant(&self, id: &str, at: u64) -> Result<&Grant> {
        self.grants
            .get(id)
            .filter(|g| g.active(at))
            .ok_or_else(|| anyhow::anyhow!("device has no active project grant"))
    }
    pub fn execution_grant(&self, id: &str, at: u64) -> Result<&Grant> {
        let grant = self.grant(id, at)?;
        ensure!(
            grant.can_execute(),
            "this project requires an execution node, maintainer or owner role to run agents"
        );
        Ok(grant)
    }
    pub fn validate(&self) -> Result<()> {
        if let Some(roster) = &self.public_reviews {
            roster.check(&self.grants)?;
        }
        ensure!(
            self.version == 1 && valid_name(&self.project) && self.epoch > 0,
            "unsupported policy"
        );
        ensure!(
            self.grants.len() <= Self::MAX_GRANTS
                && self.history.len() <= 4096
                && valid_hash(&self.key_digest),
            "invalid policy bounds"
        );
        for (id, g) in &self.grants {
            ensure!(
                g.device.id == *id
                    && valid_hash(id)
                    && valid_hash(&g.device.endpoint)
                    && valid_hash(&g.device.encryption),
                "invalid device"
            );
            ensure!(
                (g.role == Role::Owner) == (*id == self.owner),
                "invalid owner"
            );
            ensure!(
                !g.trusted || g.can_execute(),
                "review and validation require an execution role"
            );
            ensure!(
                g.active(self.issued),
                "cannot issue a new key to an expired device"
            );
        }
        ensure!(
            self.grant(&self.owner, self.issued)?.role == Role::Owner,
            "missing owner"
        );
        let p = self.grant(&self.publisher, self.issued)?;
        ensure!(
            p.maintain() && p.trusted && p.expires == 0,
            "publisher must be a permanent trusted maintainer"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    #[default]
    Routine,
    High,
    Reserved,
}

/// Shared minimums apply to manual, rule-based and learned task plans. Real
/// publication, membership and money also require their own signed grants.
pub fn minimum_risk(text: &str) -> Risk {
    let words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    let phrase = format!(" {} ", words.join(" "));
    let matches = |terms: &[&str]| terms.iter().any(|t| phrase.contains(&format!(" {t} ")));
    if matches(&[
        "release",
        "releases",
        "spending",
        "spend",
        "charge",
        "charges",
        "payment",
        "payments",
        "billing",
        "permission",
        "permissions",
        "access control",
        "grant access",
        "revoke access",
        "membership",
        "credential",
        "credentials",
        "deploy",
        "deployment",
        "publish",
    ]) {
        return Risk::Reserved;
    }
    if matches(&[
        "data loss",
        "security",
        "migration",
        "migrations",
        "backward compatibility",
        "save compatibility",
        "privacy",
        "save file",
        "save files",
        "encrypt",
        "encryption",
        "authentication",
        "authorization",
        "database",
        "delete",
        "deletion",
        "destructive",
    ]) {
        return Risk::High;
    }
    Risk::Routine
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Evolution,
    Improvement,
    Dependency,
    #[default]
    Directed,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    pub name: Id,
    pub remote: String,
    pub branch: String,
    pub revision: String,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub excluded: Vec<String>,
    #[serde(default)]
    pub writable: Vec<String>,
    #[serde(default)]
    pub generated: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub name: Id,
    pub repo: Id,
    pub argv: Vec<String>,
    #[serde(default)]
    pub visual: bool,
    /// An optional comparison performed by the verifier, outside the guest.
    /// Preserve the signed bytes of existing specifications when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_stdout: Option<String>,
    /// Wait for this entire output line before observing the private display.
    /// A cue controls timing only. The graphical evidence is still required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_after_stdout: Option<String>,
}

/// Optional reusable project knowledge for common, broad objectives.
/// Prefixes are literal words, never regular expressions or executable code.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanPattern {
    pub prefixes: Vec<String>,
    pub reason: String,
    pub tasks: Vec<Work>,
}

/// Minimum guest capacity requested by a project. A zero leaves that
/// dimension unspecified. These never change the node owner's limits.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct GuestRequirements {
    pub cores: u16,
    pub memory_mib: u32,
    pub pids: u32,
    pub seconds: u32,
    pub transfer_mib: u32,
}
impl GuestRequirements {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectSpec {
    pub version: u16,
    pub name: String,
    pub vision: String,
    pub repos: Vec<Repository>,
    pub toolchains: Map<String>,
    pub dependencies: Vec<String>,
    /// Per authorized Cargo.lock, prepare only these local packages and
    /// their transitive registry dependencies. Absence means the full lock.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub cargo_roots: Map<Vec<String>>,
    pub checks: Vec<Check>,
    pub skills: Vec<String>,
    pub tools: Vec<String>,
    pub architecture: String,
    pub min_disk_mib: u64,
    // Preserve the canonical representation of earlier signed records.
    #[serde(skip_serializing_if = "GuestRequirements::is_empty")]
    pub guest_requirements: GuestRequirements,
    pub protected_paths: Vec<String>,
    pub publish: bool,
    pub allowed_providers: BTreeSet<String>,
    /// Signed, project-wide policy for open weights on every participating node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_model_licenses: Option<crate::ModelLicenses>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan_patterns: Vec<PlanPattern>,
    /// Explicit access to the pinned commit and directory names for tools
    /// which need a real Git HEAD. Does not include history, config or blobs.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub git_metadata: BTreeSet<String>,
}

impl ProjectSpec {
    /// A repository change needs at least one author-editable source. Projects
    /// without repositories accept documents instead. Individual edits still
    /// require full path authorization, even in a mixed checkout.
    pub fn read_only_checkout(&self) -> bool {
        !self.repos.is_empty() && self.repos.iter().all(|r| r.writable.is_empty())
    }

    pub fn observe(name: &str, vision: &str) -> Self {
        Self {
            version: 1,
            name: name.into(),
            vision: vision.into(),
            allowed_providers: ["local".into()].into(),
            ..Default::default()
        }
    }
    pub fn apply_minima(&self, needs: &mut Needs) {
        let min = &self.guest_requirements;
        needs.architecture = self.architecture.clone();
        needs.tools.extend(self.toolchains.keys().cloned());
        needs.disk_mib = needs
            .disk_mib
            .max(self.min_disk_mib.min(u32::MAX as u64) as u32);
        needs.ram_mib = needs.ram_mib.max(min.memory_mib);
        needs.cores = needs.cores.max(min.cores);
        needs.seconds = needs.seconds.max(min.seconds);
    }

    /// A template has a null object ID until a person reviews real checkouts.
    /// Keep this separate from structural validation for preview and legacy replay.
    pub fn require_pinned(&self) -> Result<()> {
        self.check()?;
        ensure!(
            self.repos
                .iter()
                .all(|r| r.revision != "0000000000000000000000000000000000000000"),
            "Choose local checkouts to pin this template, or supply full nonzero commit IDs"
        );
        Ok(())
    }

    pub fn revisions(&self) -> Map<String> {
        self.repos
            .iter()
            .map(|r| (r.name.clone(), r.revision.clone()))
            .collect()
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            self.version == 1
                && !self.name.trim().is_empty()
                && self.name.len() <= 120
                && self.vision.len() <= 32_768,
            "invalid project"
        );
        ensure!(self.plan_patterns.len() <= 32, "too many planning patterns");
        let mut prefixes = BTreeSet::new();
        for pattern in &self.plan_patterns {
            ensure!(
                crate::substantive(&pattern.reason)
                    && pattern.reason.len() <= 2048
                    && (1..=32).contains(&pattern.prefixes.len()),
                "invalid plan pattern"
            );
            for prefix in &pattern.prefixes {
                ensure!(
                    (2..=24).contains(&prefix.split_whitespace().count())
                        && prefix.len() <= 180
                        && prefix.trim() == prefix
                        && prefixes.insert(prefix.to_lowercase()),
                    "ambiguous or invalid objective prefix"
                );
            }
            check_plan(&pattern.tasks)?;
        }
        let mut names = BTreeSet::new();
        for r in &self.repos {
            ensure!(
                names.insert(r.name.as_str()) && valid_name(&r.name) && !r.name.starts_with('.'),
                "invalid repository name"
            );
            ensure!(
                r.revision.len() == 40 && r.revision.bytes().all(|c| c.is_ascii_hexdigit()),
                "pin to a full Git revision"
            );
            ensure!(
                r.remote.split('/').count() == 2
                    && r.remote.split('/').all(valid_name)
                    && branch_name(&r.branch),
                "invalid GitHub repository or branch"
            );
            ensure!(
                r.inputs
                    .iter()
                    .chain(&r.excluded)
                    .chain(&r.writable)
                    .chain(&r.generated)
                    .all(|s| relative(s)),
                "unsafe repository path"
            );
        }
        ensure!(
            self.protected_paths.iter().all(|path| relative(path)),
            "protected paths must be literal repository-relative paths"
        );
        ensure!(
            self.git_metadata
                .iter()
                .all(|repo| names.contains(repo.as_str())),
            "unknown Git metadata scope"
        );
        ensure!(
            self.cargo_roots.len() <= 32,
            "too many Cargo root selections"
        );
        for (path, roots) in &self.cargo_roots {
            ensure!(
                relative(path)
                    && path.ends_with("/Cargo.lock")
                    && path
                        .split_once('/')
                        .is_some_and(|(repo, _)| names.contains(repo))
                    && self.dependencies.contains(path),
                "Cargo roots require a declared repository lockfile"
            );
            ensure!(
                (1..=32).contains(&roots.len())
                    && roots.iter().all(|s| valid_name(s) && !s.contains('.'))
                    && roots.iter().collect::<BTreeSet<_>>().len() == roots.len(),
                "choose 1 to 32 distinct local Cargo package names"
            );
        }
        let mut ids = BTreeSet::new();
        for c in &self.checks {
            ensure!(
                names.contains(c.repo.as_str())
                    && valid_name(&c.name)
                    && ids.insert(&c.name)
                    && !c.argv.is_empty()
                    && !c.argv[0].is_empty()
                    && c.argv.len() <= 128,
                "invalid validation recipe"
            );
            if let Some(expected) = &c.expected_stdout {
                ensure!(!c.visual, "use a separate output check for {}", c.name);
                // The guest captures non-UTF-8 as replacement characters.
                // Never let a lossy conversion satisfy a text comparison.
                ensure!(
                    expected.len() <= 4096
                        && !expected.trim().is_empty()
                        && !expected.contains(char::REPLACEMENT_CHARACTER)
                        && !expected
                            .replace("\r\n", "\n")
                            .chars()
                            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t')),
                    "{} needs nonblank expected output of at most 4096 bytes, with only tabs and newlines as control characters",
                    c.name
                );
            }
            if let Some(line) = &c.capture_after_stdout {
                ensure!(
                    c.visual
                        && (1..=160).contains(&line.len())
                        && line.trim() == line
                        && line.bytes().all(|b| (b' '..=b'~').contains(&b)),
                    "{} needs a visual check and a single printable ASCII capture line of up to 160 bytes",
                    c.name
                );
            }
            if c.visual {
                ensure!(
                    self.toolchains
                        .get("display")
                        .is_some_and(|v| v == "xvfb-software")
                        && !c.argv.iter().any(|a| matches!(
                            a.as_str(),
                            "--headless" | "--display-driver" | "--display"
                        ) || a.starts_with("--display=")),
                    "visual checks need a managed Xvfb display and a visible application"
                );
            }
        }
        ensure!(
            !self.publish || (!self.repos.is_empty() && !self.checks.is_empty()),
            "publication needs repositories and mandatory checks"
        );
        Ok(())
    }
}

pub fn branch_name(s: &str) -> bool {
    !s.starts_with('-')
        && s.len() <= 240
        && !s.contains("..")
        && s.split('/').all(|part| {
            valid_name(part)
                && !part.starts_with('.')
                && !part.ends_with('.')
                && !part.ends_with(".lock")
        })
}

pub fn relative(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 1024
        && !s.chars().any(|c| c.is_control() || c == '\\' || c == ':')
        && s.split('/')
            .all(|p| !matches!(p, "" | "." | "..") && !p.eq_ignore_ascii_case(".git"))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Needs {
    pub difficulty: u8,
    pub reasoning: u8,
    pub creativity: u8,
    pub precision: u8,
    pub verification: u8,
    pub seconds: u32,
    pub tokens: u32,
    pub context: u32,
    pub ram_mib: u32,
    pub disk_mib: u32,
    pub cores: u16,
    pub gpu: bool,
    pub architecture: String,
    pub tools: BTreeSet<String>,
}

impl Default for Needs {
    fn default() -> Self {
        Self {
            difficulty: 3,
            reasoning: 3,
            creativity: 2,
            precision: 4,
            verification: 3,
            seconds: 180,
            tokens: 2048,
            context: 4096,
            ram_mib: 512,
            disk_mib: 512,
            cores: 1,
            gpu: false,
            architecture: String::new(),
            tools: BTreeSet::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub key: Id,
    pub title: String,
    pub domain: String,
    pub criteria: Vec<String>,
    #[serde(default)]
    pub depends: Vec<Id>,
    #[serde(default)]
    pub risk: Risk,
    #[serde(default)]
    pub needs: Needs,
}

impl Work {
    pub const MAX_TITLE_BYTES: usize = 4096;
    pub const MAX_CRITERIA: usize = 32;
    pub const MAX_CRITERION_BYTES: usize = 2048;

    /// Projection adds the objective's numeric target to every task.
    pub fn room_for_target(tasks: &[Self]) -> bool {
        tasks
            .iter()
            .all(|work| work.criteria.len() < Self::MAX_CRITERIA)
    }

    /// A task domain is proposed by a peer. It may select a specialist, but
    /// cannot turn an unrelated permission into an implementation grant.
    pub fn can_implement(&self, capabilities: &BTreeSet<String>) -> bool {
        capabilities.contains("implement")
            || (!matches!(
                self.domain.as_str(),
                "assist"
                    | "discover"
                    | "review"
                    | "plan"
                    | "classify"
                    | "draft"
                    | "visual"
                    | "publish"
                    | "validate"
            ) && capabilities.contains(&self.domain))
    }
    pub fn check(&self) -> Result<()> {
        let n = &self.needs;
        ensure!(
            valid_name(&self.key)
                && valid_name(&self.domain)
                && !self.title.trim().is_empty()
                && self.title.len() <= Self::MAX_TITLE_BYTES,
            "invalid task identity"
        );
        ensure!(
            (1..=Self::MAX_CRITERIA).contains(&self.criteria.len())
                && self
                    .criteria
                    .iter()
                    .all(|s| !s.trim().is_empty() && s.len() <= Self::MAX_CRITERION_BYTES),
            "missing or invalid acceptance criteria"
        );
        ensure!(
            [
                n.difficulty,
                n.reasoning,
                n.creativity,
                n.precision,
                n.verification
            ]
            .iter()
            .all(|d| (1..=5).contains(d))
                && n.seconds > 0
                && n.tokens > 0
                && n.context > 0
                && n.cores > 0,
            "invalid estimates"
        );
        Ok(())
    }
}

pub const MAX_PLAN_TASKS: usize = 128;

pub fn check_plan(tasks: &[Work]) -> Result<()> {
    ensure!(
        (1..=MAX_PLAN_TASKS).contains(&tasks.len()),
        "plan needs 1 to {MAX_PLAN_TASKS} tasks"
    );
    let mut titles = BTreeSet::new();
    let mut pending = BTreeMap::new();
    for w in tasks {
        w.check()?;
        ensure!(
            w.depends.len() <= tasks.len()
                && w.depends.iter().collect::<BTreeSet<_>>().len() == w.depends.len(),
            "duplicate or excessive dependencies"
        );
        ensure!(
            titles.insert(w.title.trim().to_lowercase())
                && pending.insert(&w.key, &w.depends).is_none(),
            "duplicate task"
        );
    }
    let mut ready = BTreeSet::new();
    while !pending.is_empty() {
        let n = pending.len();
        pending.retain(|k, d| {
            if d.iter().all(|v| ready.contains(v.as_str())) {
                ready.insert(k.as_str());
                false
            } else {
                true
            }
        });
        ensure!(pending.len() < n, "cyclic or missing dependency");
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Avatar {
    pub version: u8,
    pub face: u8,
    pub hair: u8,
    pub eyes: u8,
    pub expression: u8,
    pub outfit: u8,
    pub accessory: u8,
    pub skin: u8,
    pub hair_color: u8,
    pub eye_color: u8,
    pub accent: u8,
}
impl Default for Avatar {
    fn default() -> Self {
        Self {
            version: 1,
            face: 0,
            hair: 0,
            eyes: 0,
            expression: 0,
            outfit: 0,
            accessory: 0,
            skin: 0,
            hair_color: 0,
            eye_color: 0,
            accent: 0,
        }
    }
}
impl Avatar {
    pub fn valid(&self) -> bool {
        self.version == 1
            && self.face < 3
            && self.hair < 6
            && self.eyes < 4
            && self.expression < 4
            && self.outfit < 4
            && self.accessory < 6
            && self.skin < 6
            && self.hair_color < 10
            && self.eye_color < 8
            && self.accent < 8
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentPersonality {
    Curious,
    Pragmatic,
    Reflective,
    Methodical,
    Inventive,
    Collaborative,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub presentation: String,
    pub avatar: Avatar,
    /// Chosen from a bounded catalog. Personality confers no capability or
    /// scheduling weight. Earlier signatures omit this field entirely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personality: Option<AgentPersonality>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Agent {
    /// Opaque per-incarnation nonce. Keep the original v1 identity and
    /// signed event bytes for profiles created before lifecycle management.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<Id>,
    /// No local aliases, paths or license files in the replicated profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_license: Option<crate::ModelLicense>,
    pub node: Id,
    pub provider: Id,
    pub model: String,
    pub family: String,
    pub profile: Profile,
    pub capabilities: BTreeSet<String>,
    pub context: u32,
}
impl Agent {
    pub fn visual_review(&self) -> bool {
        matches!(self.provider.as_str(), "codex" | "claude")
            && self.capabilities.contains("review")
            && self.capabilities.contains("visual")
    }
    pub fn id(&self) -> Id {
        Self::identity_at(
            &self.node,
            &self.provider,
            &self.model,
            self.generation.as_deref(),
        )
    }
    pub fn identity_at(node: &str, provider: &str, model: &str, generation: Option<&str>) -> Id {
        match generation {
            Some(scope) => digest(&("agent/v2", node, provider, model, scope)),
            None => Self::identity(node, provider, model),
        }
    }
    pub fn identity(node: &str, provider: &str, model: &str) -> Id {
        digest(&("agent/v1", node, provider, model))
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            valid_name(&self.provider)
                && self
                    .generation
                    .as_deref()
                    .is_none_or(|nonce| valid_hash(nonce) && nonce != "0".repeat(64))
                && (self.provider == "local" || self.weight_license.is_none())
                && valid_hash(&self.node)
                && !self.model.is_empty()
                && self.model.len() <= 160
                && !self.family.is_empty()
                && self.family.len() <= 160
                && self.context >= 256,
            "invalid agent"
        );
        ensure!(
            !self.profile.name.trim().is_empty()
                && self.profile.name.len() <= 72
                && self.profile.presentation.len() <= 100
                && self.profile.avatar.valid(),
            "invalid agent profile"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub millis: u64,
    pub peak_mib: u64,
    pub disk_mib: u64,
    pub tools: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Organization,
    Project,
    Task(Id),
    Assistance(Id),
    Review(Id),
    Direct(Id),
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub title: String,
    pub text: String,
    pub evidence: Vec<Id>,
    pub alternatives: Vec<String>,
    pub links: Vec<Id>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Finding {
    pub check: String,
    pub passed: bool,
    pub proof: Id,
    /// A deterministic failure observed by the verifier outside the guest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Id>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stage {
    pub repo: Id,
    pub base: Id,
    pub head: Id,
    pub pr: u64,
    pub merge: Option<Id>,
}

/// A publisher attests to a required run under one particular installation
/// grant. Only the digest of the local enrollment is shared with peers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FailedPublication {
    pub candidate: Id,
    pub repo: Id,
    pub app_id: u64,
    pub run_id: u64,
    pub enrollment: Id,
    pub journal: Id,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    pub repo: Id,
    pub base: Id,
    pub head: Id,
    pub merge: Id,
    pub pr: u64,
}

/// The publisher observed an exact reviewed change already on a local
/// branch. This describes no GitHub operation or pull request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ExternalCommit {
    pub repo: Id,
    pub base: Id,
    pub commit: Id,
    pub tree: Id,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    pub spec: Id,
    pub manifest: Id,
    pub chunks: BTreeSet<Id>,
    pub bytes: u64,
}
/// A claim is bound to the exact plan and Git inputs its author saw.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkBasis {
    pub spec: Id,
    pub work: Id,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    ModelTrial {
        change: crate::TrialAction,
    },
    Project {
        spec: Box<ProjectSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous: Option<Id>,
    },
    Snapshot {
        snapshot: Snapshot,
    },
    Profile {
        agent: Agent,
    },
    /// The owning device can end future assignments without deleting history.
    RetireAgent {
        agent: Id,
    },
    Objective {
        id: Id,
        title: String,
        priority: Priority,
        revision: u32,
    },
    Goal {
        id: Id,
        title: String,
        priority: Priority,
        revision: u32,
        goal: crate::Goal,
    },
    Intake {
        previous: Option<Id>,
        spec: Id,
        settings: Option<IntakeSettings>,
    },
    ImportIssue {
        grant: Id,
        issue: Issue,
        title: String,
        body: String,
    },
    DismissIntake {
        objective: Id,
        revision: u32,
    },
    FollowUp {
        grant: Id,
        candidate: Id,
        reviewer: Id,
    },
    /// Optional extra suggestions after adopting the original maintenance
    /// objective. The owner must approve every new finite window.
    MaintenanceWindow {
        scope: Id,
        terms: Option<crate::RenewalTerms>,
    },
    Opportunity {
        basis: Id,
        agent: Id,
        title: String,
        reference: String,
        evidence: String,
    },
    Plan {
        objective: Id,
        revision: u32,
        tasks: Vec<Work>,
    },
    Claim {
        task: Id,
        agent: Id,
        attempt: Id,
        score: u32,
        until: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        basis: Option<WorkBasis>,
    },
    Start {
        attempt: Id,
    },
    Checkpoint {
        attempt: Id,
        summary: String,
        artifact: Option<Id>,
        suspend: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        continued_from: Option<Id>,
    },
    Continue {
        attempt: Id,
        summary: String,
        artifact: Id,
        usage: Usage,
    },
    Failed {
        attempt: Id,
        reason: String,
        usage: Usage,
    },
    Submit {
        attempt: Id,
        artifact: Id,
        changes: BTreeSet<Id>,
        coauthors: BTreeSet<Id>,
        usage: Usage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rebased_from: Option<Id>,
    },
    Validate {
        candidate: Id,
        checks: Vec<Finding>,
    },
    Reproduce {
        candidate: Id,
        observations: Vec<crate::Observation>,
    },
    ChallengeFinding {
        record: Id,
        reason: String,
    },
    ResolveFinding {
        record: Id,
        challenge: Id,
        uphold: bool,
        reason: String,
    },
    Review {
        candidate: Id,
        reviewer: Id,
        approve: bool,
        blocking: bool,
        evidence: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        reruns: Vec<Finding>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suggestion: Option<Suggestion>,
    },
    VisualAssessment {
        candidate: Id,
        proofs: BTreeSet<Id>,
        approve: bool,
        evidence: String,
    },
    Permit {
        candidate: Id,
    },
    Publication {
        candidate: Id,
        stage: Stage,
    },
    /// Opens exactly one new round and preserves the old publication hold.
    ReopenAfterCheck {
        task: Id,
        round: u32,
        reason: String,
        failure: FailedPublication,
    },
    /// The publisher compared the effective files of both encrypted changes.
    /// This rejects one retry without clearing the failed PR's journal.
    RejectRepeatedCorrection {
        failure: Id,
        candidate: Id,
        compared: [Id; 2],
    },
    /// Attestation that each recorded pull was observed closed without a
    /// merge. This is neither a delivery receipt nor authority to merge.
    ConfirmClosed {
        candidate: Id,
        failure: Id,
        correction: Id,
        closed: Map<Stage>,
    },
    Accept {
        candidate: Id,
        receipts: Vec<Receipt>,
    },
    Adopt {
        candidate: Id,
        commits: Vec<ExternalCommit>,
    },
    Reopen {
        task: Id,
        round: u32,
        accepted: Option<Id>,
        reason: String,
    },
    Message {
        channel: Channel,
        agent: Option<Id>,
        text: String,
    },
    Mention {
        task: Id,
        round: u32,
        target: Id,
        text: String,
    },
    Handoff {
        attempt: Id,
        summary: String,
        artifact: Option<Id>,
        usage: Usage,
    },
    Advice {
        request: Id,
        agent: Option<Id>,
        text: String,
    },
    Knowledge {
        note: Note,
    },
    Pause {
        paused: bool,
    },
    OrganizationPause {
        paused: bool,
    },
    Announcement {
        text: String,
    },
    Question {
        task: Id,
        round: u32,
        text: String,
    },
    Answer {
        task: Id,
        round: u32,
        question: String,
        text: String,
    },
    Cancel {
        task: Id,
        round: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub project: Id,
    pub epoch: u64,
    pub policy: Id,
    pub author: Id,
    pub seq: u64,
    pub time: u64,
    pub parents: Vec<Id>,
    pub lamport: u64,
    pub action: Action,
}
