//! A public listing is an invitation to do one implementation. It is not a
//! project-wide grant, a provider credential, or proof of funding.
use super::*;
use kithrail_identity::{Charter, check_operator_key};
use std::collections::BTreeSet;

mod delivery;
#[cfg(test)]
pub(super) mod tests;
mod worker;

const LISTING: &str = "kithrail/public-task/v1";
const CONTACT: &str = "kithrail/public-contact/v1";
const POLICY: &str = "kithrail/public-work-policy/v1";
const ENABLED: &str = "private-farm/public-enabled/v1";
const RECORDS: &str = "private-farm/public-projects/v1";
const DAY: u64 = 86_400;
pub const DELIVERY_LIMIT: usize = kithrail_sync::offers::MAX_DELIVERY;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listing {
    version: u16,
    publisher: Id,
    device: Id,
    project: Id,
    policy: Id,
    spec: Id,
    snapshot: Id,
    objective: Id,
    revision: u32,
    task: Id,
    work: Id,
    language: String,
    license: String,
    mode: Mode,
    #[serde(deserialize_with = "Option::deserialize")]
    scheduler: Option<Id>,
    #[serde(deserialize_with = "Option::deserialize")]
    agreement: Option<Id>,
    issued_at: u64,
    expires_at: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    listing: Signed<Listing>,
    invite: String,
    ticket: Option<Signed<String>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    project: Id,
    objective: Id,
    revision: u32,
    device: Id,
    language: String,
    license: String,
    mode: Mode,
    scheduler: Option<Id>,
    agreement: Option<Id>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    publishers: BTreeSet<Id>,
    languages: BTreeSet<String>,
    licenses: BTreeSet<String>,
    binding: Id,
    mode: Mode,
    scheduler: Option<Id>,
    max_projects: u16,
    // Existing signatures authorized only the first listing for a project.
    #[serde(default = "one_task", skip_serializing_if = "first_only")]
    max_tasks_per_project: u16,
    max_snapshot_mib: u32,
    hours: u16,
    // Keep the signed representation of existing manual policies unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    watch_permits: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sources: Vec<kithrail_sync::offers::Pin>,
}

fn one_task() -> u16 {
    1
}

fn first_only(n: &u16) -> bool {
    *n == 1
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    Describe {
        project: Id,
        objective: Id,
        revision: u32,
    },
    Issue {
        offer: Box<Offer>,
    },
    Source {
        device: Id,
        hours: u16,
    },
    Queue {
        offer: Box<Offer>,
    },
    Outbox,
    Withdraw {
        listing: Id,
    },
    Authorize {
        rules: Box<Rules>,
        approval: Option<Id>,
    },
    Pause,
    Resume,
    Revoke {
        project: Option<Id>,
    },
    Binding {
        project: Id,
    },
    Receive {
        delivery: Box<Delivery>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Authority {
    version: u16,
    device: Id,
    rules: Rules,
    worker: Id,
    limits: Id,
    pairing: Option<Id>,
    issued_at: u64,
    expires_at: u64,
    nonce: Id,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Consent {
    approved: Option<Signed<Authority>>,
    paused: bool,
    clock: u64,
}

// A publisher's route is committed alongside membership. A power loss
// between that commit and the separate contact book write is retryable.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Contact {
    #[default]
    Missing,
    Pending(Signed<String>),
    Installed,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    listing: Signed<Listing>,
    consent: Id,
    epoch: u64,
    accepted_at: u64,
    enrolled: bool,
    revoked: bool,
    #[serde(default)]
    contact: Contact,
    // Keep replay guards in the same encrypted transaction as the new
    // listing. No invitation or peer address is needed for a past task.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    previous: Vec<PastTask>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PastTask {
    listing: Id,
    objective: Id,
    agreement: Option<Id>,
}

impl Entry {
    fn has_slot(&self, max: u16) -> bool {
        self.enrolled && !self.revoked && self.previous.len() + 1 < usize::from(max)
    }

    fn used_agreement(&self, agreement: &Id) -> bool {
        self.listing.value.agreement.as_ref() == Some(agreement)
            || self
                .previous
                .iter()
                .any(|task| task.agreement.as_ref() == Some(agreement))
    }
}

#[derive(Clone, Default)]
pub(super) struct Public {
    consent: Consent,
    // Keep every managed project gated even after consent is revoked, a
    // wallet is lost, a scheduler hold is released, or a backup is restored.
    entries: Map<Entry>,
    preview: Option<pin::Preview>,
    deadline: Option<Instant>,
    observed: u64,
}

fn public_key(key: &str) -> bool {
    hash(key) && check_operator_key(key).is_ok()
}

fn language(name: &str, path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, s)| s);
    matches!(
        (name, ext),
        ("python", Some("py" | "pyi"))
            | ("rust", Some("rs"))
            | ("go", Some("go"))
            | ("javascript", Some("js" | "jsx" | "mjs"))
            | ("typescript", Some("ts" | "tsx"))
    )
}

fn declared_license(s: &str) -> bool {
    valid_name(s)
        && !matches!(
            s.to_ascii_lowercase().as_str(),
            "unknown" | "none" | "noassertion"
        )
}

fn permit_scope(base: &str, listing: &Signed<Listing>, agreement: &str) -> Id {
    digest(&("public-task-permit/v1", base, listing.hash(), agreement))
}

fn volunteer_scope(base: &str, listing: &Signed<Listing>) -> Id {
    digest(&("public-volunteer-permit/v1", base, listing.hash()))
}

fn supported(name: &str) -> bool {
    matches!(name, "python" | "rust" | "go" | "javascript" | "typescript")
}

fn terms(mode: Mode, scheduler: Option<&str>, device: &str) -> bool {
    match (mode, scheduler) {
        (Mode::Volunteer, None) => true,
        (Mode::Volunteer | Mode::Funded | Mode::Reward, Some(s)) => public_key(s) && s != device,
        _ => false,
    }
}

fn work(v: &View, task: &Task) -> Id {
    digest(&(
        "public-task-work/v1",
        &v.objectives[&task.objective],
        v.goals.get(&task.objective),
        task,
    ))
}

impl Listing {
    fn check(&self, at: u64) -> Result<()> {
        ensure!(
            self.version == 1
                && public_key(&self.publisher)
                && public_key(&self.device)
                && self.publisher != self.device
                && self.scheduler.as_ref() != Some(&self.publisher)
                && valid_name(&self.project)
                && valid_name(&self.objective)
                && self.revision > 0
                && self
                    .task
                    .strip_prefix(&format!("{}/{}/", self.objective, self.revision))
                    .is_some_and(valid_name)
                && [&self.policy, &self.spec, &self.snapshot, &self.work]
                    .iter()
                    .all(|s| hash(s))
                && supported(&self.language)
                && declared_license(&self.license)
                && terms(self.mode, self.scheduler.as_deref(), &self.device)
                && match self.mode {
                    Mode::Volunteer => self.agreement.is_none(),
                    _ => self.agreement.as_deref().is_some_and(hash),
                }
                && self.issued_at <= at
                && at < self.expires_at
                && self.expires_at - self.issued_at <= DAY,
            "invalid, expired or unsupported public listing"
        );
        Ok(())
    }

    fn charter(&self, ch: &Charter, at: u64) -> Result<()> {
        let policy = ch.current();
        let grant = policy.execution_grant(&self.device, at)?;
        ensure!(
            ch.head() == self.policy
                && policy.project == self.project
                && policy.owner == self.publisher
                && policy.publisher == self.publisher
                && !policy.allow_publish
                && grant.role == Role::Executor
                && !grant.trusted
                && grant.expires == self.expires_at
                && policy.author_identified(&self.device),
            "public work requires the listed owner, signed membership, expiry and proposal-only access"
        );
        Ok(())
    }

    fn matches(&self, v: &View) -> bool {
        v.project == self.project
            && !v.paused
            && v.conflicts.is_empty()
            && digest(&v.spec) == self.spec
            && v.snapshot
                .as_ref()
                .is_some_and(|s| s.spec == self.spec && digest(s) == self.snapshot)
            && v.objectives.get(&self.objective).is_some_and(|o| {
                o.planned
                    && o.revision == self.revision
                    && v.goal_problem(o).is_none()
                    && !v.dismissed.contains(&o.id)
            })
            && v.tasks.get(&self.task).is_some_and(|t| {
                t.objective == self.objective
                    && t.revision == self.revision
                    && !t.cancelled
                    && t.accepted.is_none()
                    && t.question.is_none()
                    && t.round == 0
                    && t.work.risk == Risk::Routine
                    && t.work.depends.is_empty()
                    && work(v, t) == self.work
            })
            && v.tasks
                .values()
                .filter(|t| t.objective == self.objective && t.revision == self.revision)
                .count()
                == 1
    }

    fn source(&self, v: &View, limit_mib: u32) -> Result<()> {
        ensure!(
            self.matches(v),
            "public objective, task, policy or snapshot changed"
        );
        let spec = &v.spec;
        spec.require_pinned()?;
        ensure!(
            !spec.publish
                && spec.repos.len() == 1
                && spec.tools.is_empty()
                && spec.skills.is_empty()
                && spec.dependencies.is_empty()
                && spec.cargo_roots.is_empty()
                && spec.git_metadata.is_empty()
                && spec.allowed_providers.contains("local")
                && !spec.checks.is_empty()
                && spec.checks.iter().all(|c| !c.visual)
                && spec.repos[0].generated.is_empty()
                && !spec.repos[0].writable.is_empty()
                && spec.repos[0]
                    .writable
                    .iter()
                    .all(|p| language(&self.language, p))
                && v.snapshot
                    .as_ref()
                    .is_some_and(|s| s.bytes > 0 && s.bytes <= u64::from(limit_mib) * 1_048_576),
            "public tasks require a bounded source snapshot, explicit writable files, isolated checks and no external tools"
        );
        Ok(())
    }
}

impl Runtime {
    // Reissue the invitation under the current charter. Registering the
    // operator group after membership can rotate a previous invitation.
    // Only the listing is eligible for a separate scheduler export.
    fn issue_public(&self, offer: Offer) -> Result<Delivery> {
        let v = self.access(&offer.project)?;
        let ch = self.db.charter(&offer.project)?;
        let at = now();
        let grant = ch.current().execution_grant(&offer.device, at)?;
        let t = v
            .tasks
            .values()
            .find(|t| t.objective == offer.objective && t.revision == offer.revision)
            .context("plan one public objective first")?;
        let listing = Listing {
            version: 1,
            publisher: self.db.identity().id(),
            device: offer.device,
            project: offer.project,
            policy: ch.head(),
            spec: digest(&v.spec),
            snapshot: digest(
                v.snapshot
                    .as_ref()
                    .context("share a project snapshot first")?,
            ),
            objective: offer.objective,
            revision: offer.revision,
            task: t.id.clone(),
            work: work(&v, t),
            language: offer.language,
            license: offer.license,
            mode: offer.mode,
            scheduler: offer.scheduler,
            agreement: offer.agreement,
            issued_at: at,
            expires_at: grant.expires,
        };
        listing.check(at)?;
        listing.charter(&ch, at)?;
        listing.source(&v, 512)?;
        ensure!(
            v.epoch == ch.current().epoch
                && self.db.pending(&v.project)? == 0
                && v.state(t, at) == State::Ready,
            "wait for a complete, ready task"
        );
        let signed = self.db.identity().sign(LISTING, listing);
        ensure!(
            serde_json::to_vec(&signed)?.len() <= 4096,
            "listing too large"
        );
        self.public_envelope(&ch, signed)
    }

    fn public_envelope(&self, ch: &Charter, signed: Signed<Listing>) -> Result<Delivery> {
        let invite = ch.invitation(
            self.db.identity(),
            &signed.value.device,
            signed.value.expires_at,
        )?;
        let ticket = self
            .peer
            .as_ref()
            .map(|p| p.address(&signed.value.project).to_ticket())
            .transpose()?
            .map(|t| self.db.identity().sign(CONTACT, t));
        let delivery = Delivery {
            listing: signed,
            invite,
            ticket,
        };
        ensure!(
            serde_json::to_vec(&delivery)?.len() <= DELIVERY_LIMIT,
            "private delivery exceeds limit"
        );
        Ok(delivery)
    }
}

impl Public {
    pub(super) fn load(db: &Store) -> Result<Self> {
        let mut consent: Consent = db.local(ENABLED)?.unwrap_or_default();
        let mut entries: Map<Entry> = db.local(RECORDS)?.unwrap_or_default();
        let at = now();
        if let Some(signed) = &consent.approved
            && (signed.value.device != db.identity().id()
                || signed.verify(POLICY, &signed.value.device).is_err())
        {
            consent = Consent::default();
        }
        for entry in entries.values_mut() {
            let value = &entry.listing.value;
            if value.device != db.identity().id()
                || entry.listing.verify(LISTING, &value.publisher).is_err()
            {
                entry.revoked = true;
            }
        }
        let deadline = consent.approved.as_ref().and_then(|s| {
            Instant::now().checked_add(Duration::from_secs(s.value.expires_at.saturating_sub(at)))
        });
        Ok(Self {
            consent,
            entries,
            deadline,
            observed: at,
            ..Default::default()
        })
    }

    fn policy(&self, at: u64) -> Option<&Signed<Authority>> {
        self.consent.approved.as_ref().filter(|p| {
            !self.consent.paused
                && at >= self.observed.max(self.consent.clock).max(p.value.issued_at)
                && at < p.value.expires_at
                && self.deadline.is_some_and(|d| Instant::now() < d)
        })
    }

    fn active(&self, project: &str, at: u64) -> Option<(&Authority, &Entry)> {
        let policy = self.policy(at)?;
        let e = self.entries.get(project)?;
        (e.consent == policy.hash()
            && !e.revoked
            && at >= e.accepted_at
            && at < e.listing.value.expires_at)
            .then_some((&policy.value, e))
    }

    fn status(&self) -> Value {
        let at = now();
        let projects=self.entries.iter().map(|(p,e)| {
            let l=&e.listing.value;
            let status=if e.revoked {"revoked"}
                else if at>=l.expires_at {"expired"}
                else if self.active(p,at).is_none() {"disabled"}
                else if !e.enrolled {"awaiting_verified_snapshot"}
                else if l.scheduler.is_none() {"enrolled"}
                else {"permit_required"};
            json!({"project":p,"listing":e.listing.hash(),"publisher":l.publisher,
                "listings_received":e.previous.len()+1,
                "objective":l.objective,"task":l.task,"mode":l.mode,"expires_at":l.expires_at,"status":status})
        }).collect::<Vec<_>>();
        json!({"enabled":self.policy(at).is_some(),"paused":self.consent.paused,
            "policy":self.consent.approved,"projects":projects,
            "inbox":self.policy(at).map(folder)})
    }

    pub(super) fn allows(&self, v: &View, job: &Job) -> bool {
        if !self.entries.contains_key(&job.project) {
            return true;
        }
        let Some((owner, entry)) = self.active(&job.project, now()) else {
            return false;
        };
        let listing = &entry.listing.value;
        entry.enrolled
            && v.epoch == entry.epoch
            && listing.matches(v)
            && job.task.as_ref() == Some(&listing.task)
            && matches!(job.op, Operation::Implement { .. })
            && job.agent.as_ref() == Some(&owner.worker)
            && job.binding_id() == Some(owner.rules.binding.as_str())
            && job.local()
            && job
                .provider
                .as_ref()
                .is_some_and(|p| matches!(&p.binding().payment, Payment::Free))
    }

    pub(super) fn paid(&self, project: &str) -> Option<bool> {
        self.entries
            .get(project)
            .map(|e| e.listing.value.mode != Mode::Volunteer)
    }

    // A supervised volunteer has the same admission gate as paid work, but
    // never registers for a reward or provides a financial agreement.
    pub(super) fn scheduled(&self, project: &str) -> bool {
        self.entries
            .get(project)
            .is_some_and(|e| e.listing.value.scheduler.is_some())
    }
}

fn folder(policy: &Signed<Authority>) -> String {
    format!("public-work-{}", policy.hash())
}

impl Runtime {
    fn public_terms(&self, state: &Inner, r: &Rules) -> Result<(Id, Id, Profile)> {
        let settings = &state.settings;
        let vm = settings
            .vm
            .as_ref()
            .context("install a private Linux guest first")?;
        ensure!(
            !vm.diagnostics
                && vm.limits.download_mib == 0
                && settings.contribution.enabled
                && state.offer.is_none()
                && !self.stop.is_cancelled()
                && r.max_snapshot_mib <= vm.limits.transfer_mib
                && r.max_snapshot_mib <= settings.max_cache_mib
                && r.max_snapshot_mib <= settings.max_sync_mib,
            "review resource limits and enable isolated contribution first"
        );
        let mut b = settings
            .bindings
            .get(&r.binding)
            .context("choose an available local implementation model")?
            .clone();
        ensure!(
            !b.disabled
                && matches!(b.endpoint, Endpoint::Local { .. })
                && matches!(b.payment, Payment::Free)
                && b.skills.contains("implement")
                && state.adapters.contains_key(&b.id),
            "choose an enabled, free local implementation model"
        );
        let agent = workflow::identity(&self.db.identity().id(), &b);
        let profile = self
            .db
            .local::<Profile>(&workflow::profile_key(&agent))?
            .filter(|p| prompts::full_name(&p.name))
            .context("finish the agent's local introduction first")?;
        b.projects.clear();
        let physical = self.db.physical_limits()?;
        let scope = digest(&(
            "public-work-limits/v1",
            &b,
            &profile,
            settings.limits(),
            vm,
            &settings.contribution,
            settings.license_revision(),
            &physical["expected"],
        ));
        Ok((scope, agent, profile))
    }

    fn check_public_policy(&self, state: &Inner, owner: &Authority) -> Result<Profile> {
        let (limits, agent, profile) = self.public_terms(state, &owner.rules)?;
        ensure!(
            owner.limits == limits
                && owner.worker == agent
                && (owner.pairing.is_none()
                    || owner.pairing.as_ref() == Some(&self.public_pairing()?)),
            "the model, installation, limits or receiving wallet changed. Review the public work policy again"
        );
        Ok(profile)
    }

    fn authorize_public(
        &self,
        state: &mut Inner,
        rules: Rules,
        approval: Option<Id>,
    ) -> Result<Value> {
        let at = now();
        let old = state.farm.public.preview.take();
        let device = self.db.identity().id();
        ensure!(
            state.farm.public.consent.approved.is_none(),
            "revoke the previous public work policy first"
        );
        ensure!(
            (1..=32).contains(&rules.publishers.len())
                && rules
                    .publishers
                    .iter()
                    .all(|p| p != &device && Some(p) != rules.scheduler.as_ref() && public_key(p))
                && !rules.languages.is_empty()
                && rules.languages.iter().all(|l| supported(l))
                && (1..=32).contains(&rules.licenses.len())
                && rules.licenses.iter().all(|s| declared_license(s))
                && (1..=32).contains(&rules.max_projects)
                && (1..=32).contains(&rules.max_tasks_per_project)
                && (1..=512).contains(&rules.max_snapshot_mib)
                && (1..=720).contains(&rules.hours)
                && (!rules.watch_permits || rules.scheduler.is_some())
                && terms(rules.mode, rules.scheduler.as_deref(), &device),
            "review publisher, license, language, resource and scheduler limits"
        );
        self.check_offer_sources(&rules)?;
        let (limits, worker, profile) = self.public_terms(state, &rules)?;
        let pairing = (rules.mode != Mode::Volunteer)
            .then(|| self.public_pairing())
            .transpose()?;
        let terms = digest(&(
            "public-work-choice/v1",
            &rules,
            &device,
            &limits,
            &worker,
            &pairing,
        ));
        if let Some(token) = approval {
            ensure!(
                old.is_some_and(|p| p.current(&token, &terms, at)),
                "preview expired or changed. Review the current policy first"
            );
            let duration = u64::from(rules.hours) * 3600;
            let signed = self.db.identity().sign(
                POLICY,
                Authority {
                    version: 1,
                    device,
                    rules,
                    worker,
                    limits,
                    pairing,
                    issued_at: at,
                    expires_at: at + duration,
                    nonce: id(),
                },
            );
            let dir = self.home.join(folder(&signed));
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
            }
            #[cfg(windows)]
            kithrail_windows::create_dir(&dir)?;
            files::directory(&dir)?;
            let consent = Consent {
                approved: Some(signed),
                paused: false,
                clock: at,
            };
            self.db.set_local(ENABLED, &consent)?;
            state.farm.public.consent = consent;
            state.farm.public.deadline = Some(Instant::now() + Duration::from_secs(duration));
            state.farm.public.observed = at;
            state.farm.revision += 1;
            return Ok(state.farm.public.status());
        }
        let preview = pin::Preview::new(terms, at);
        let token = preview.token.clone();
        state.farm.public.preview = Some(preview);
        let settings = &state.settings;
        Ok(
            json!({"approval":token,"device":device,"rules":rules,"agent":worker,"shared_profile":profile,
            "model":settings.bindings[&rules.binding].model,"limits":settings.limits(),
            "contribution":settings.contribution,"physical":self.db.physical_limits()?["limits"],
            "pairing":pairing,"register_for_payment":pairing.is_some(),"publication":false,
            "permit_pickup":{"enabled":rules.watch_permits,"local_health_report":rules.watch_permits,
                "scheduler_stops":rules.watch_permits,"financial_signatures":false},
            "tools":false,"host_paths":false,"spending":false}),
        )
    }
}

impl Inner {
    pub(crate) fn pause_public(&mut self, db: &Store) -> Result<()> {
        if self.farm.public.consent.approved.is_none() {
            return Ok(());
        }
        self.farm.public.consent.paused = true;
        self.farm.public.consent.clock = self
            .farm
            .public
            .consent
            .clock
            .max(self.farm.public.observed)
            .max(now());
        self.stop_public_jobs(None);
        // A delayed, unconsumed permit written before a pause must not be
        // picked up on resume. Rotate the authorization and folder together.
        let watched = self
            .farm
            .grants
            .iter()
            .filter(|(project, grant)| {
                grant.inbox.is_some() && self.farm.public.entries.contains_key(*project)
            })
            .map(|(project, _)| project.clone())
            .collect::<Vec<_>>();
        for project in watched {
            self.revoke_farm(&project);
        }
        db.set_local(ENABLED, &self.farm.public.consent)
    }

    fn stop_public_jobs(&mut self, project: Option<&str>) {
        self.farm.public.preview = None;
        self.farm.revision += 1;
        for job in self.jobs.values() {
            if self.farm.public.entries.contains_key(&job.project)
                && project.is_none_or(|p| p == job.project)
            {
                job.token.cancel();
            }
        }
        let keys = self
            .farm
            .active
            .iter()
            .filter_map(|(key, a)| {
                let p = &a.permit.project;
                (self.farm.public.entries.contains_key(p) && project.is_none_or(|which| which == p))
                    .then(|| key.clone())
            })
            .collect::<Vec<_>>();
        for key in keys {
            self.cancel_farm(&key);
        }
    }
}

impl Runtime {
    pub(crate) fn public_work(&self, request: Request) -> Result<Value> {
        let mut state = self.state.lock();
        let at = now();
        match request {
            Request::Describe {
                project,
                objective,
                revision,
            } => {
                let v = self.access(&project)?;
                let charter = self.db.charter(&project)?;
                ensure!(
                    charter.current().owner == self.db.identity().id()
                        && v.epoch == charter.current().epoch
                        && self.db.pending(&project)? == 0,
                    "the current project owner must describe this work"
                );
                let mut matching = v
                    .tasks
                    .values()
                    .filter(|task| task.objective == objective && task.revision == revision);
                let task = matching
                    .next()
                    .context("unknown public objective revision")?;
                ensure!(
                    matching.next().is_none()
                        && v.state(task, at) == State::Ready
                        && task.work.risk == Risk::Routine
                        && task.work.depends.is_empty(),
                    "expected one ready routine task"
                );
                return Ok(json!({"work":work(&v,task),"task":task.id,
                    "policy":charter.head(),"spec":digest(&v.spec),
                    "snapshot":digest(v.snapshot.as_ref().context("missing snapshot")?),
                    "authorized":false}));
            }
            Request::Issue { offer } => {
                return Ok(serde_json::to_value(self.issue_public(*offer)?)?);
            }
            Request::Source { device, hours } => {
                let peer = self
                    .peer
                    .as_ref()
                    .context("start private peer synchronization")?;
                return Ok(serde_json::to_value(peer.offer_source(device, hours)?)?);
            }
            Request::Queue { offer } => return self.queue_public(*offer),
            Request::Outbox => return self.public_outbox(),
            Request::Withdraw { listing } => return self.withdraw_public(&listing),
            Request::Status => return Ok(state.farm.public.status()),
            Request::Receive { delivery } => return self.receive_public(&mut state, *delivery),
            Request::Authorize { rules, approval } => {
                return self.authorize_public(&mut state, *rules, approval);
            }
            Request::Pause => state.pause_public(&self.db)?,
            Request::Resume => {
                let mut updated = state.farm.public.clone();
                updated.consent.paused = false;
                let policy = updated
                    .policy(at)
                    .context("review the expired public policy again")?;
                self.check_public_policy(&state, &policy.value)?;
                updated.consent.clock = at;
                self.db.set_local(ENABLED, &updated.consent)?;
                state.farm.public = updated;
                state.farm.revision += 1;
            }
            Request::Revoke { project } => {
                if let Some(ref p) = project {
                    let entry = state
                        .farm
                        .public
                        .entries
                        .get_mut(p)
                        .context("unknown public project")?;
                    entry.revoked = true;
                    entry.contact = Contact::Missing;
                    state.revoke_farm(p);
                } else {
                    state.farm.public.consent = Consent::default();
                    for e in state.farm.public.entries.values_mut() {
                        e.revoked = true;
                        e.contact = Contact::Missing;
                    }
                    let ids = state
                        .farm
                        .public
                        .entries
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>();
                    for id in ids {
                        state.revoke_farm(&id);
                    }
                }
                state.stop_public_jobs(project.as_deref());
                self.db.set_local_batch(&[
                    (RECORDS, json!(state.farm.public.entries)),
                    (ENABLED, json!(state.farm.public.consent)),
                ])?;
            }
            Request::Binding { project } => {
                let (policy, entry) = state
                    .farm
                    .public
                    .active(&project, at)
                    .context("no active listing")?;
                let l = &entry.listing.value;
                ensure!(
                    entry.enrolled && l.scheduler.is_some(),
                    "an enrolled public listing with a scheduler is required"
                );
                let view = self.access(&project)?;
                let scope = self.checked_farm_scope(
                    &state,
                    &view,
                    &l.objective,
                    &policy.worker,
                    Kind::Implement,
                    l.mode,
                )?;
                return Ok(json!({"listing":entry.listing,"base_scope":scope.base}));
            }
        }
        self.bump("");
        Ok(state.farm.public.status())
    }

    fn checked_contact(
        &self,
        listing: &Listing,
        charter: &Charter,
        signed: &Signed<String>,
        at: u64,
    ) -> Result<kithrail_sync::Address> {
        signed.verify(CONTACT, &listing.publisher)?;
        let contact = kithrail_sync::Address::from_ticket(&signed.value)?;
        ensure!(
            contact.project == listing.project
                && contact.addr.id.to_string()
                    == charter
                        .current()
                        .grant(&listing.publisher, at)?
                        .device
                        .endpoint,
            "contact differs from the verified publisher"
        );
        self.peer
            .as_ref()
            .context("start private peer synchronization to accept a contact")?
            .check_contact(&contact)?;
        Ok(contact)
    }

    fn save_public_contact(
        &self,
        state: &mut Inner,
        project: &str,
        contact: Contact,
    ) -> Result<()> {
        let mut entries = state.farm.public.entries.clone();
        entries
            .get_mut(project)
            .context("unknown public project")?
            .contact = contact;
        self.db.set_local(RECORDS, &entries)?;
        state.farm.public.entries = entries;
        Ok(())
    }

    fn retry_public_contact(&self, state: &mut Inner, project: &str) -> Result<()> {
        let at = now();
        let (owner, entry) = state
            .farm
            .public
            .active(project, at)
            .context("inactive public offer")?;
        let Contact::Pending(signed) = &entry.contact else {
            return Ok(());
        };
        self.check_public_policy(state, owner)?;
        let listing = &entry.listing.value;
        ensure!(state.focus.policy.projects.includes(project) && listing.project == project);
        listing.check(at)?;
        let charter = self.db.charter(project)?;
        listing.charter(&charter, at)?;
        let address = self.checked_contact(listing, &charter, signed, at)?;
        self.peer
            .as_ref()
            .context("publisher is offline")?
            .pair_if_absent(&address, &listing.policy)?;
        self.save_public_contact(state, project, Contact::Installed)?;
        self.bump(project);
        Ok(())
    }

    fn receive_public(&self, state: &mut Inner, packet: Delivery) -> Result<Value> {
        let at = now();
        let queue = &state.farm.public;
        let approved = queue.policy(at).context("public task pickup is disabled")?;
        let auth = &approved.value;
        let rules = &auth.rules;
        let l = &packet.listing.value;
        ensure!(
            serde_json::to_vec(&packet)?.len() <= DELIVERY_LIMIT
                && serde_json::to_vec(&packet.listing)?.len() <= 4096
                && rules.publishers.contains(&l.publisher)
                && rules.mode == l.mode
                && rules.scheduler == l.scheduler
                && rules.languages.contains(&l.language)
                && rules.licenses.contains(&l.license)
                && l.device == auth.device
                && l.expires_at <= auth.expires_at
                && state.focus.policy.projects.includes(&l.project),
            "the listing is outside the reviewed policy"
        );
        packet.listing.verify(LISTING, &l.publisher)?;
        l.check(at)?;
        self.check_public_policy(state, auth)?;
        let id = packet.listing.hash();
        if queue
            .entries
            .get(&l.project)
            .is_some_and(|e| e.listing.hash() != id)
        {
            return self.receive_next_public(state, packet, at);
        }
        if let Some(prior) = queue.entries.get(&l.project) {
            ensure!(
                !prior.revoked && prior.listing.hash() == id && prior.consent == approved.hash(),
                "this public project was already seen"
            );
            // An offline envelope can be redelivered with a signed route.
            // No second membership, assignment, grant or permit is created.
            if !prior.enrolled
                && matches!(prior.contact, Contact::Missing)
                && let Some(signed) = packet.ticket
            {
                ensure!(queue.active(&l.project, at).is_some());
                let invitation =
                    Charter::join(self.db.identity(), &l.publisher, &packet.invite, at)?;
                l.charter(&invitation, at)?;
                let current = self.db.charter(&l.project)?;
                l.charter(&current, at)?;
                self.checked_contact(l, &current, &signed, at)?;
                self.save_public_contact(state, &l.project, Contact::Pending(signed))?;
            }
            self.retry_public_contact(state, &l.project)?;
            return Ok(json!({"listing":id,"duplicate":true}));
        }
        let consent = approved.hash();
        ensure!(
            queue.entries.len() < 256
                && queue
                    .entries
                    .values()
                    .filter(|e| e.consent == consent)
                    .count()
                    < usize::from(rules.max_projects)
                && !state.settings.projects.contains_key(&l.project)
                && !self.db.projects()?.contains(&l.project)
                && l.agreement
                    .as_ref()
                    .is_none_or(|id| !queue.entries.values().any(|e| e.used_agreement(id))),
            "public project limit reached, agreement already used or project already known"
        );
        let ch = Charter::join(self.db.identity(), &l.publisher, &packet.invite, at)?;
        l.charter(&ch, at)?;
        if let Some(signed) = &packet.ticket {
            self.checked_contact(l, &ch, signed, at)?;
        }
        let p = l.project.clone();
        let accepted = Entry {
            listing: packet.listing,
            consent,
            epoch: ch.current().epoch,
            accepted_at: at,
            enrolled: false,
            revoked: false,
            contact: packet.ticket.map(Contact::Pending).unwrap_or_default(),
            previous: Vec::new(),
        };
        let mut entries = queue.entries.clone();
        entries.insert(p.clone(), accepted);
        // A concurrent manual join cannot be overwritten, even if it happens
        // after verification. No model is assigned until the signed data arrives.
        self.db.join_public(&ch, &entries)?;
        state.farm.public.entries = entries;
        state.farm.revision += 1;
        self.bump(&p);
        self.retry_public_contact(state, &p)?;
        Ok(json!({"listing":id,"project":p,"awaiting_verified_snapshot":true}))
    }

    pub(super) fn checked_farm_scope(
        &self,
        state: &Inner,
        v: &View,
        objective: &str,
        agent: &str,
        kind: Kind,
        mode: Mode,
    ) -> Result<CheckedScope> {
        let base = self.base_farm_scope(state, v, objective, agent, kind, mode)?;
        if !state.farm.public.entries.contains_key(&v.project) {
            return Ok(CheckedScope {
                base,
                public_permit: None,
            });
        }
        let (owner, e) = state
            .farm
            .public
            .active(&v.project, now())
            .context("public task inactive")?;
        let l = &e.listing.value;
        self.check_public_policy(state, owner)?;
        let grant = state.farm.grant(&v.project, now())?;
        ensure!(
            l.scheduler.as_ref() == Some(&grant.signer)
                && owner.rules.scheduler == l.scheduler
                && owner.rules.mode == mode
                && grant.mode == mode
                && mode == l.mode
                && kind == Kind::Implement
                && agent == owner.worker
                && objective == l.objective
                && e.enrolled
                && l.matches(v)
                && v.epoch == e.epoch
                && self.db.charter(&v.project)?.head() == l.policy,
            "public task, worker or payment agreement changed"
        );
        let scope = match (mode, &l.agreement) {
            (Mode::Volunteer, None) => volunteer_scope(&base, &e.listing),
            (Mode::Reward | Mode::Funded, Some(agreement)) => {
                permit_scope(&base, &e.listing, agreement)
            }
            _ => anyhow::bail!("invalid public assignment terms"),
        };
        Ok(CheckedScope {
            public_permit: Some(scope),
            base,
        })
    }
}

impl Public {
    pub(super) fn deadline_for(&self, project: &str) -> Option<u64> {
        self.entries
            .get(project)
            .map(|e| e.listing.value.expires_at)
    }
}

impl Runtime {
    pub(super) fn expire_public(&self, state: &mut Inner) {
        let at = now();
        let public = &state.farm.public;
        if public.consent.approved.is_none() || public.consent.paused {
            return;
        }
        if public.policy(at).is_none_or(|policy| {
            state.offer.is_none() && self.check_public_policy(state, &policy.value).is_err()
        }) {
            let _ = state.pause_public(&self.db);
            return;
        }
        state.farm.public.observed = at;
        for job in state.jobs.values() {
            if state.farm.public.entries.contains_key(&job.project)
                && self
                    .access(&job.project)
                    .and_then(|v| self.check_public_job(state, &v, job))
                    .is_err()
            {
                job.token.cancel();
            }
        }
    }
}

impl Listing {
    /// Only this recipient may supply the author signature for this public
    /// task. The listing never confers evaluator or publication privileges.
    pub(crate) fn delivery_author<'a>(
        signed: &'a Signed<Self>,
        v: &View,
        charter: &Charter,
        objective: &Objective,
        completed: bool,
        at: u64,
    ) -> Result<&'a Id> {
        let l = &signed.value;
        ensure!(
            serde_json::to_vec(signed)?.len() <= 4096
                && l.mode == Mode::Funded
                && l.objective == objective.id
                && l.revision == objective.revision,
            "expected the funded listing for this objective revision"
        );
        l.check(at)?;
        l.charter(charter, at)?;
        signed.verify(LISTING, &l.publisher)?;
        if completed {
            let task = v.tasks.get(&l.task).context("missing public task")?;
            let c = task
                .accepted
                .as_ref()
                .and_then(|id| v.candidates.get(id))
                .context("the listed implementation has not been adopted")?;
            let (spec, path) = v.publication_path(&l.spec)?;
            ensure!(
                path.first().is_some_and(|first| first.id == c.id)
                    && c.gate(v.epoch, &v.spec) == Gate::Adopted
                    && c.epoch == v.epoch
                    && c.task == l.task
                    && c.round == task.round
                    && c.authors.len() == 1
                    && c.authors
                        .iter()
                        .all(|agent| v.agents.get(agent).is_some_and(|a| a.node == l.device)),
                "require the listed author's externally integrated change"
            );
            // The publisher advanced the base and set the accepted candidate.
            // Recheck the exact pre-work task, snapshot and input restrictions.
            let mut original = v.clone();
            original.spec = spec;
            original
                .tasks
                .get_mut(&l.task)
                .context("missing public task")?
                .accepted = None;
            l.source(&original, 512)?;
        } else {
            l.source(v, 512)?;
        }
        Ok(&l.device)
    }
}
