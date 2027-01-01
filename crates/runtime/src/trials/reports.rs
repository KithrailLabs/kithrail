//! Reports are signed project evidence. Preserve pre-registry knowledge
//! entries. Resolve new typed references to independent signed objects.
//! Never trust a title, reported score, or model name as execution authority.
use super::*;
use hub::Pin;
use kithrail_identity::Signed;

const DOMAIN: &str = "kithrail/model-comparison/cpu/v1";
const TITLE: &str = "Local model comparison";
const LIMIT: u32 = 16 * 1024;
const AGE: u64 = 60 * 24 * 3600;
mod panel;
pub(super) mod study;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Conditions {
    runtime: Id,
    arch: Id,
    threads: u8,
    model_arch: Id,
    tensor_kinds: BTreeSet<u32>,
    context: u32,
    ram_mib: u32,
    licenses: Vec<(String, Id, ModelLicense, Id)>,
}
impl Conditions {
    pub(super) fn read(trial: &hub::Trial) -> Result<Self> {
        Self::inspect(&trial.proof, trial.authorized.candidate(), &trial.path)
    }
    pub(super) fn inspect(
        proof: &Proof,
        candidate: &Weight,
        path: &std::path::Path,
    ) -> Result<Self> {
        proof.verify(candidate)?;
        Ok(Self {
            runtime: format!("mistralrs-0.8.1-cpu-{}", env!("CARGO_PKG_VERSION")),
            arch: std::env::consts::ARCH.into(),
            threads: 2,
            model_arch: candidate.architecture.clone(),
            tensor_kinds: proof.tensor_kinds(path)?,
            context: candidate.model.context,
            ram_mib: candidate.model.ram_mib,
            licenses: proof
                .chain
                .iter()
                .map(|c| {
                    (
                        c.repository.clone(),
                        c.revision.clone(),
                        c.license,
                        c.sha256.clone(),
                    )
                })
                .collect(),
        })
    }
    fn check(&self, pin: &Pin) -> bool {
        valid_name(&self.runtime)
            && valid_name(&self.arch)
            && valid_name(&self.model_arch)
            && self.threads == 2
            && (2048..=8192).contains(&self.context)
            && self.ram_mib > 0
            && !self.tensor_kinds.is_empty()
            && self
                .tensor_kinds
                .iter()
                .all(|k| matches!(k,0..=3|6..=15|30))
            && self
                .licenses
                .first()
                .is_some_and(|(repo, rev, _, _)| repo == &pin.repository && rev == &pin.revision)
            && self.licenses.len() <= 16
            && self.licenses.iter().all(|(repo, rev, license, sha)| {
                repo.split_once('/').is_some_and(|(publisher, model)| {
                    hub::publisher(publisher)
                        && model.len() <= 128
                        && model
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                }) && rev.len() == 40
                    && rev.bytes().all(|c| c.is_ascii_hexdigit())
                    && *license == pin.license
                    && valid_hash(sha)
            })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Report {
    node: Id,
    project: Id,
    at: u64,
    suite: Id,
    pub skill: Skill,
    pub pin: Pin,
    score: Score,
    incumbent: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conditions: Option<Conditions>,
}
impl Report {
    fn memory_floor(&self) -> u64 {
        let download = (self.pin.bytes * 5).div_ceil(4 * MIB) + 1024;
        download
            .max(self.score.peak_mib)
            .max(self.conditions.as_ref().map_or(0, |c| u64::from(c.ram_mib)))
    }
    fn key(&self) -> TrialKey {
        TrialKey {
            weights: self.pin.sha256.clone(),
            manifest: self.pin.manifest_sha256.clone(),
            suite: self.suite.clone(),
            skill: self.skill.name().into(),
        }
    }
    fn stamp(&self, object: Id) -> TrialStamp {
        TrialStamp {
            key: self.key(),
            object,
            correct: self.score.correct,
            unsafe_approval: self.score.unsafe_approval,
        }
    }
    fn verify(record: Signed<Self>, policy: &Policy, at: u64) -> Result<Self> {
        let value = &record.value;
        record.verify(DOMAIN, &value.node)?;
        value.pin.check()?;
        let g = policy.execution_grant(&value.node, at)?;
        ensure!(
            g.trusted
                && value.project == policy.project
                && value.suite == probes::suite()
                && value.at <= at.saturating_add(60)
                && at.saturating_sub(value.at) <= AGE
                && value.score.consistent(value.skill)
                && value
                    .conditions
                    .as_ref()
                    .is_none_or(|c| value.score.cases.is_some() && c.check(&value.pin))
                && value.incumbent <= 6
                && value.score.millis <= 240_000
                && value.score.peak_mib <= 4_194_304
                && (value.skill == Skill::Review || !value.score.unsafe_approval),
            "Stale, ineligible or incompatible model report"
        );
        Ok(record.value)
    }
    #[cfg(test)]
    fn note(&self, object: Id) -> Note {
        Note {
            title: TITLE.into(),
            text: format!(
                "{} · {} · {} of 6 synthetic checks on CPU. The strongest local comparison scored {} of 6. {} weights.{} Reproduce independently before using this model.",
                self.pin.repository,
                self.skill.name(),
                self.score.correct,
                self.incumbent,
                self.pin.license,
                if self.score.unsafe_approval {
                    " The trial approved an invalid change."
                } else {
                    ""
                }
            ),
            links: vec![],
            alternatives: vec![],
            evidence: vec![object],
        }
    }

    /// A signed report can rule out a known source before spending a retest
    /// window. Legacy reports may only identify the weight publisher. The
    /// hub must still verify the complete source chain before any transfer.
    fn publisher_hold(&self, policy: &TrialPolicy) -> Option<&'static str> {
        if !hub::approved(&self.pin.repository, &policy.publishers) {
            return Some("This publisher has no local trial grant.");
        }
        self.conditions
            .as_ref()?
            .licenses
            .iter()
            .skip(1)
            .any(|(repo, ..)| !hub::approved(repo, &policy.publishers))
            .then_some("A declared base model publisher has no local trial grant.")
    }

    pub(super) fn suitable(
        &self,
        node: &str,
        policy: &TrialPolicy,
        allowed: &ModelLicenses,
        excluded: &BTreeSet<Id>,
        available: u64,
    ) -> bool {
        policy.try_reports
            && self.node != node
            && self.score.adequate()
            && self.publisher_hold(policy).is_none()
            && self.pin.bytes <= available
            && !excluded.contains(&self.pin.sha256)
            && allowed.0.contains(&self.pin.license)
    }
}

impl Runtime {
    /// Support from multiple distinct trusted nodes is useful for ordering
    /// retests. Never transfer someone else's screen into a local rating.
    pub(super) fn recommendation(
        &self,
        v: &View,
        policy: &TrialPolicy,
        licenses: &ModelLicenses,
        excluded: &BTreeSet<Id>,
        available: u64,
        eligible: impl Fn(Skill) -> bool,
    ) -> Result<Option<Report>> {
        if !policy.try_reports {
            return Ok(None);
        }
        let evidence = self.comparisons(v)?;
        let node = self.db.identity().id();
        let charter = self.db.charter(&v.project)?;
        let p = charter.current();
        let at = now();
        let own = p.evaluator(&node, at);
        let independent = |r: &Report| {
            p.evaluator(&r.node, at)
                .is_some_and(|seat| Some(seat) != own)
        };
        let memory = {
            let state = self.state.lock();
            state
                .health
                .free_mib
                .saturating_sub(u64::from(state.settings.contribution.min_free_mib))
        };
        // Keep dissenting votes. An older observation without conditions
        // cannot override a declared base on this exact comparison.
        let reports = evidence
            .rows
            .iter()
            .filter(|(k, seats)| {
                !evidence.excluded(k)
                    && seats.values().all(|(_, r)| {
                        r.memory_floor() <= memory
                            && (!independent(r) || r.publisher_hold(policy).is_none())
                    })
            })
            .flat_map(|(_, seats)| seats.values())
            .filter(|(_, r)| independent(r))
            .map(|(_, r)| r.clone())
            .collect::<Vec<_>>();
        Ok(ranked(
            &reports, &node, policy, licenses, excluded, available, eligible,
        )
        .cloned())
    }

    #[cfg(test)]
    pub(super) fn reports(&self, v: &View) -> Result<Vec<Report>> {
        Ok(self.comparisons(v)?.active().cloned().collect())
    }

    pub(super) fn report_trial(
        &self,
        v: &View,
        grant: &Grant,
        proof: &Proof,
        row: &ResultRow,
        token: &CancellationToken,
    ) -> Result<Option<Id>> {
        if !grant.policy.share_reports {
            return Ok(None);
        }
        let signer = self.db.identity();
        let data = Report {
            node: signer.id(),
            project: v.project.clone(),
            at: now(),
            suite: probes::suite().into(),
            skill: row.skill,
            pin: proof.pin()?,
            score: row.score.context("No benchmark result")?,
            incumbent: row.incumbent,
            conditions: row.conditions.clone(),
        };
        let signed = signer.sign(DOMAIN, data);
        let bytes = serde_json::to_vec(&signed)?;
        ensure!(bytes.len() <= LIMIT as usize, "Model comparison too large");
        let charter = self.db.charter(&v.project)?;
        let record = Report::verify(signed, charter.current(), now())?;
        let _lease = self.db.preserve();
        let state = self.state.lock();
        ensure!(
            !token.is_cancelled()
                && !self.stop.is_cancelled()
                && state.trial_hold().is_none()
                && grants(&self.db)?.get(&v.project) == Some(grant),
            "Comparison sharing cancelled"
        );
        let object = self.db.put(&v.project, &bytes)?;
        self.db.append_from_local::<Map<Grant>>(
            &v.project,
            GRANTS,
            Action::ModelTrial {
                change: TrialAction::Record {
                    stamp: record.stamp(object.clone()),
                },
            },
            |current, all| {
                ensure!(
                    !current.paused
                        && all.get(&v.project) == Some(grant)
                        && grant_scope(current, &state.settings, &grant.policy) == grant.scope
                        && !token.is_cancelled(),
                    "The trial policy changed"
                );
                Ok(())
            },
        )?;
        drop(state);
        self.bump(&v.project);
        Ok(Some(object))
    }
}

fn ranked<'a>(
    reports: &'a [Report],
    node: &str,
    policy: &TrialPolicy,
    licenses: &ModelLicenses,
    excluded: &BTreeSet<Id>,
    available: u64,
    eligible: impl Fn(Skill) -> bool,
) -> Option<&'a Report> {
    // Bounded, deduplicated observations from verified project evidence.
    reports
        .iter()
        .filter(|r| eligible(r.skill) && r.suitable(node, policy, licenses, excluded, available))
        .filter_map(|r| {
            let mut support = 0;
            let mut passed = 0;
            for other in reports
                .iter()
                .filter(|other| other.pin == r.pin && other.skill == r.skill)
            {
                if other.score.unsafe_approval {
                    return None;
                }
                support += if other.score.adequate() { 1_i32 } else { -1 };
                passed += u32::from(other.score.correct);
            }
            (support > 0).then_some(((support, passed, std::cmp::Reverse(r.pin.bytes), r.at), r))
        })
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;
    pub(super) fn report(signer: &Identity, project: &str) -> Report {
        Report {
            node: signer.id(),
            project: project.into(),
            at: now(),
            suite: probes::suite().into(),
            skill: Skill::Geometry,
            pin: Pin {
                repository: "Qwen/Example-GGUF".into(),
                revision: "f".repeat(40),
                file: "Example-Q4.gguf".into(),
                bytes: 64 * MIB,
                sha256: "4".repeat(64),
                license: ModelLicense::Apache2,
                manifest_sha256: "3".repeat(64),
            },
            score: Score {
                correct: 6,
                ..Default::default()
            },
            incumbent: 4,
            conditions: None,
        }
    }
    #[test]
    fn verified_disagreement_and_unsafe_approvals_hold_back_referrals() {
        let policy = TrialPolicy {
            try_reports: true,
            ..super::super::tests::policy()
        };
        let mut a = report(&Identity::generate(), "p");
        a.skill = Skill::Review;
        let mut b = a.clone();
        b.node = Identity::generate().id();
        let mut c = b.clone();
        c.node = Identity::generate().id();
        c.pin.sha256 = "5".repeat(64);
        let pick = |rows: &[Report]| {
            ranked(
                rows,
                "self",
                &policy,
                &ModelLicenses::default(),
                &BTreeSet::new(),
                128 * MIB,
                |skill| skill == Skill::Review,
            )
            .map(|r| r.pin.sha256.clone())
        };
        assert_eq!(
            pick(&[c.clone(), a.clone(), b.clone()]),
            Some(a.pin.sha256.clone())
        );
        b.score.correct = 2;
        assert_eq!(pick(&[a.clone(), b.clone()]), None);
        b.score.unsafe_approval = true;
        assert_eq!(pick(&[a, b, c.clone()]), Some(c.pin.sha256));
    }

    #[test]
    fn untrusted_stale_modified_or_redirected_reports_cannot_choose_a_download() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("local"), Identity::generate())?;
        let p = db.create(crate::tests::project())?;
        let charter = db.charter(&p)?;
        let signed = db.identity().sign(DOMAIN, report(db.identity(), &p));
        let verify = |s| Report::verify(s, charter.current(), now());
        let r = verify(signed.clone())?;
        let mut tampered = signed.clone();
        tampered.value.score.correct = 3;
        assert!(verify(tampered).is_err());
        let other = Identity::generate();
        assert!(verify(other.sign(DOMAIN, report(&other, &p))).is_err());
        let mutate = |change: fn(&mut Report)| {
            let mut r = signed.value.clone();
            change(&mut r);
            verify(db.identity().sign(DOMAIN, r)).is_err()
        };
        assert!(mutate(|v| v.at = 1));
        assert!(mutate(|v| v.score.correct = 7));
        assert!(mutate(|v| v.project = id()));
        assert!(mutate(|v| v.suite = "old".into()));
        assert!(mutate(
            |v| v.pin.repository = "https://example.test/model".into()
        ));
        let policy = TrialPolicy {
            try_reports: true,
            ..super::super::tests::policy()
        };
        assert!(r.suitable(
            &other.id(),
            &policy,
            &ModelLicenses::default(),
            &BTreeSet::new(),
            64 * MIB
        ));
        assert!(!r.suitable(
            &r.node,
            &policy,
            &ModelLicenses::default(),
            &BTreeSet::new(),
            64 * MIB
        ));
        assert!(!r.suitable(
            &other.id(),
            &policy,
            &ModelLicenses([ModelLicense::Mit].into()),
            &BTreeSet::new(),
            64 * MIB
        ));
        assert!(!r.suitable(
            &other.id(),
            &policy,
            &ModelLicenses::default(),
            &BTreeSet::new(),
            63 * MIB
        ));
        assert!(!r.suitable(
            &other.id(),
            &policy,
            &ModelLicenses::default(),
            &[r.pin.sha256.clone()].into(),
            64 * MIB
        ));
        Ok(())
    }
}
