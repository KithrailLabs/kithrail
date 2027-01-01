//! The ordinary discovery allowance is one suggestion per direction. An
//! explicit owner signature can authorize a finite sequence after it. Replay
//! uses event times only. Local admission separately checks the live clock.
use crate::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

const HOUR: u64 = 3_600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewalTerms {
    pub count: u8,
    pub hours: u16,
    pub cooldown_hours: u8,
}

impl RenewalTerms {
    pub fn check(self) -> Result<()> {
        ensure!(
            (1..=8).contains(&self.count)
                && (1..=168).contains(&self.hours)
                && (1..=24).contains(&self.cooldown_hours),
            "choose 1–8 extra suggestions, a 1–168 hour window and a 1–24 hour cooldown"
        );
        ensure!(
            u16::from(self.count - 1) * u16::from(self.cooldown_hours) < self.hours,
            "the window would expire before all proposed cooldowns could pass"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenewalWindow {
    pub revision: Id,
    pub direction: Id,
    pub epoch: u64,
    pub started: u64,
    pub terms: Option<RenewalTerms>,
    pub used: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenewalOrigin {
    pub grant: Id,
    pub direction: Id,
    pub predecessor: Id,
    pub number: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewalPhase {
    Disabled,
    Changed,
    Expired,
    Exhausted,
    Paused,
    WaitingForFirst,
    AwaitingDelivery,
    CoolingDown,
    Busy,
    Ready,
}

#[derive(Debug, Serialize)]
pub struct RenewalProgress {
    pub phase: RenewalPhase,
    pub remaining: u8,
    pub expires: Option<u64>,
    pub earliest: Option<u64>,
    pub predecessor: Option<Id>,
}

impl RenewalProgress {
    fn empty(phase: RenewalPhase) -> Self {
        Self {
            phase,
            remaining: 0,
            expires: None,
            earliest: None,
            predecessor: None,
        }
    }
}

impl View {
    fn maintenance_idle(&self) -> bool {
        !self.paused
            && substantive(&self.spec.vision)
            && !self.objectives.values().any(|o| self.needs_plan(o))
            && !self.tasks.values().any(|t| {
                !t.cancelled
                    && t.accepted.is_none()
                    && self
                        .objectives
                        .get(&t.objective)
                        .is_some_and(|o| o.revision == t.revision)
            })
    }

    /// Keep the original ID stable for older signed opportunities.
    pub fn maintenance_direction(&self) -> Id {
        let directions: Vec<_> = self
            .objectives
            .values()
            .filter(|o| o.priority >= Priority::Directed)
            .map(|o| (&o.id, &o.title, o.revision, o.priority))
            .collect();
        digest(&(
            "maintenance/v1",
            &self.project,
            &self.spec.vision,
            directions,
        ))
    }

    pub fn discovery_basis(&self) -> Option<Id> {
        if !self.maintenance_idle() {
            return None;
        }
        let basis = self.maintenance_direction();
        (!self.objectives.contains_key(&basis)).then_some(basis)
    }

    /// A later owner grant must follow the last actual suggestion for this
    /// direction, even after the previous grant was exhausted or revoked.
    fn latest_maintenance<'a>(&'a self, direction: &str) -> Option<(&'a Id, u32)> {
        self.maintenance
            .iter()
            .filter_map(|(key, source)| {
                if key == direction {
                    return Some((key, 0));
                }
                let continuation = source.renewal.as_ref()?;
                (continuation.direction == direction).then_some((key, continuation.number))
            })
            .max_by_key(|(_, n)| *n)
    }

    pub fn renewal_scope(&self) -> Id {
        let direction = self.maintenance_direction();
        digest(&(
            "maintenance-window/v1",
            &self.project,
            self.epoch,
            digest(&self.spec),
            &direction,
            self.latest_maintenance(&direction),
            &self.renewals,
        ))
    }

    pub fn check_renewal_change(&self, terms: Option<RenewalTerms>, at: u64) -> Result<()> {
        let Some(terms) = terms else {
            ensure!(
                self.renewals.as_ref().is_some_and(|w| w.terms.is_some()),
                "no renewal window to stop"
            );
            return Ok(());
        };
        terms.check()?;
        ensure!(
            substantive(&self.spec.vision),
            "set a project vision before allowing extra suggestions"
        );
        ensure!(
            at.checked_add(u64::from(terms.hours) * HOUR).is_some(),
            "window exceeds supported time"
        );
        ensure!(
            matches!(
                self.renewal_progress(at).phase,
                RenewalPhase::Disabled
                    | RenewalPhase::Changed
                    | RenewalPhase::Expired
                    | RenewalPhase::Exhausted
            ),
            "stop the active renewal window first"
        );
        Ok(())
    }

    pub(crate) fn apply_renewal_window(
        &mut self,
        id: &str,
        e: &Event,
        p: &Policy,
        scope: &str,
        terms: Option<RenewalTerms>,
    ) -> Result<()> {
        let member = p.grant(&e.author, e.time)?;
        ensure!(
            e.author == p.owner && member.trusted && member.maintain(),
            "only the project owner can change maintenance renewals"
        );
        ensure!(
            self.renewal_scope() == scope,
            "project changed. Inspect maintenance again"
        );
        self.check_renewal_change(terms, e.time)?;
        if let Some(settings) = terms {
            ensure!(
                member.expires == 0 || member.expires >= e.time + u64::from(settings.hours) * HOUR,
                "renewals cannot outlive the owner's project permission"
            );
            ensure!(
                self.renewals.as_ref().is_none_or(|w| e.time >= w.started),
                "the previous window was signed later than this request"
            );
        }
        // A disabled revision remains as a tombstone against previous previews.
        self.renewals = Some(RenewalWindow {
            revision: id.into(),
            direction: self.maintenance_direction(),
            epoch: self.epoch,
            started: e.time,
            terms,
            used: 0,
        });
        Ok(())
    }

    pub(crate) fn maintenance_delivered(&mut self, task: &str, at: u64) {
        if let Some(source) = self.maintenance.get_mut(&self.tasks[task].objective) {
            source.last_delivery = Some(source.last_delivery.unwrap_or(0).max(at));
        }
    }

    /// Accepting a plan, voting or approving a PR cannot open another slot.
    /// Every current task needs its own reviewed integration. Reopened and
    /// cancelled tasks stop this sequence, including after restart.
    fn delivery(&self, objective: &str) -> Option<(u64, Id)> {
        let request = self.objectives.get(objective)?;
        let at = self.maintenance.get(objective)?.last_delivery?;
        let mut outcomes = vec![];
        for task in self
            .tasks
            .values()
            .filter(|t| t.objective == objective && t.revision == request.revision)
        {
            let c = self.candidates.get(task.accepted.as_ref()?)?;
            if task.cancelled
                || task.question.is_some()
                || c.reopened
                || !c.integrated()
                || c.round != task.round
                || c.task != task.id
                || c.reviews
                    .values()
                    .filter(|vote| vote.approve && !vote.blocking)
                    .count()
                    < 2
            {
                return None;
            }
            outcomes.push((&task.id, &c.id));
        }
        (request.planned && !outcomes.is_empty()).then(|| (at, digest(&outcomes)))
    }

    fn renewal_step(&self, at: u64) -> (RenewalProgress, Option<(Id, RenewalOrigin)>) {
        use RenewalPhase::*;
        let Some((w, terms)) = self.renewals.as_ref().and_then(|w| Some((w, w.terms?))) else {
            return (RenewalProgress::empty(Disabled), None);
        };
        let expires = w.started.saturating_add(u64::from(terms.hours) * HOUR);
        let mut progress = RenewalProgress {
            expires: Some(expires),
            ..RenewalProgress::empty(Changed)
        };
        if w.epoch != self.epoch || w.direction != self.maintenance_direction() {
            return (progress, None);
        }
        if at < w.started || at >= expires {
            progress.phase = Expired;
            return (progress, None);
        }
        if w.used >= terms.count {
            progress.phase = Exhausted;
            return (progress, None);
        }
        progress.remaining = terms.count - w.used;
        if self.paused {
            progress.phase = Paused;
            return (progress, None);
        }
        let Some((prior, index)) = self.latest_maintenance(&w.direction) else {
            progress.phase = WaitingForFirst;
            return (progress, None);
        };
        progress.predecessor = Some(prior.clone());
        let Some((delivered, outcomes)) = self.delivery(prior) else {
            progress.phase = AwaitingDelivery;
            return (progress, None);
        };
        let earliest = delivered.saturating_add(u64::from(terms.cooldown_hours) * HOUR);
        progress.earliest = Some(earliest);
        if at < earliest {
            progress.phase = CoolingDown;
            return (progress, None);
        }
        if !self.maintenance_idle() {
            progress.phase = Busy;
            return (progress, None);
        }
        let Some(number) = index.checked_add(1) else {
            progress.phase = Exhausted;
            return (progress, None);
        };
        let origin = RenewalOrigin {
            grant: w.revision.clone(),
            direction: w.direction.clone(),
            predecessor: prior.clone(),
            number,
        };
        let basis = digest(&("maintenance-renewal/v1", &origin, outcomes, delivered));
        if self.objectives.contains_key(&basis) {
            progress.phase = Exhausted;
            return (progress, None);
        }
        progress.phase = Ready;
        (progress, Some((basis, origin)))
    }

    pub fn renewal_progress(&self, at: u64) -> RenewalProgress {
        self.renewal_step(at).0
    }

    pub fn maintenance_basis(&self, at: u64) -> Option<Id> {
        self.discovery_basis()
            .or_else(|| self.renewal_step(at).1.map(|(id, _)| id))
    }

    pub(crate) fn maintenance_origin(
        &self,
        basis: &str,
        reference: &str,
        evidence: &str,
        at: u64,
    ) -> Result<Option<RenewalOrigin>> {
        if self.discovery_basis().as_deref() == Some(basis) {
            return Ok(None);
        }
        let (_, origin) = self
            .renewal_step(at)
            .1
            .filter(|(key, _)| key == basis)
            .context("maintenance opportunity is obsolete")?;
        let known = substantive(reference) && self.spec.vision.contains(reference);
        let scoped = relative(reference)
            && reference.split_once('/').is_some_and(|(name, path)| {
                self.spec.repos.iter().any(|r| {
                    let matches = |p: &String| {
                        path == p
                            || path
                                .strip_prefix(p.as_str())
                                .is_some_and(|t| t.starts_with('/'))
                    };
                    r.name == name
                        && r.inputs.iter().any(matches)
                        && !r.excluded.iter().any(matches)
                })
            });
        ensure!(known || scoped, "maintenance needs a project reference");
        let normalize = |s: &str| {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        let wanted = normalize(evidence);
        ensure!(
            !self
                .maintenance
                .values()
                .filter_map(|s| self.knowledge.get(&s.note))
                .any(|n| {
                    n.text
                        .rsplit_once("\n\nReference · ")
                        .is_some_and(|(prior, _)| normalize(prior) == wanted)
                }),
            "the same maintenance evidence has already been submitted"
        );
        Ok(Some(origin))
    }
}
