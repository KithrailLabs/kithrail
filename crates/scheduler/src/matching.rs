//! Soft estimates only. No project authority or minimum qualifying score.
use super::{Experience, Funding, Stats};
use serde::Serialize;

/// Comparable basis points, not a calibrated probability of correctness.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct Rating {
    pub score: u32,
    pub observations: u64,
    pub calls: u64,
}
impl Default for Rating {
    fn default() -> Self {
        Self {
            score: 5000,
            observations: 0,
            calls: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Fit {
    pub classify: Rating,
    pub plan: Rating,
    pub implement: Rating,
    pub geometry: Rating,
    pub review: Rating,
    pub assist: Rating,
    pub discover: Rating,
    /// Device-local calibration. Only a relevant bid exposes one sample count.
    #[serde(skip)]
    pub edits: Option<EditScores>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditScores {
    pub first: u8,
    pub correction: u8,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct EditEvidence {
    pub correction: bool,
    pub exact: u8,
}

impl EditScores {
    pub(super) fn evidence(self, correction: bool) -> Option<EditEvidence> {
        let exact = if correction {
            self.correction
        } else {
            self.first
        };
        (exact <= 3).then_some(EditEvidence { correction, exact })
    }
}

impl EditEvidence {
    /// Three small exercises can move the multiplier by at most 0.0288.
    /// The queue further discounts this as project outcomes accrue.
    pub(super) fn prior(self) -> f64 {
        (2. * f64::from(self.exact) - 3.) * 300.
    }
}

impl Rating {
    /// A validated plan or proposal counts once, even when generating it
    /// took multiple turns. A deterministic fallback earns no model credit.
    pub fn validated(&mut self, valid: u64, invalid: u64) {
        let outcomes = valid.saturating_add(invalid);
        if outcomes == 0 {
            return;
        }
        self.score = ((self.score as f64 * 4. + 10000. * valid as f64) / (4. + outcomes as f64))
            .round()
            .clamp(0., 10000.) as u32;
        self.observations = outcomes;
    }

    fn estimate(history: &Experience, review: bool) -> Self {
        let counts = |s: &Stats| {
            if review {
                (s.accurate as f64, s.reviews)
            } else {
                // The same reopened candidate no longer counts as a success.
                (
                    0.8 * s.accepted as f64 + 0.2 * s.first_pass as f64,
                    s.attempts,
                )
            }
        };
        let (success, observations) = counts(&history.personal);
        let mut wins = 2. + success;
        let mut total = 4. + observations as f64;
        for (other, limit) in [(&history.version, 6), (&history.family, 4)] {
            let (good, n) = counts(other);
            let weight = n.min(limit) as f64;
            wins += weight * (good + 1.) / (n as f64 + 2.);
            total += weight;
        }
        Self {
            score: (10000. * wins / total).round().clamp(0., 10000.) as u32,
            observations,
            calls: 0,
        }
    }

    /// Signed catalog tags can inform a cold start. They carry less weight
    /// than outcomes and cannot remove a candidate or grant access.
    pub fn prior(&mut self, points: i32) {
        let weight = 4. / (4. + self.observations as f64 + self.calls as f64);
        self.score = (self.score as f64 + f64::from(points.clamp(-1500, 1500)) * weight)
            .round()
            .clamp(0., 10000.) as u32;
    }

    /// Count interrupted turns separately. Completing a generation is weak
    /// evidence of reliability, not proof that its proposal was correct.
    pub fn reliability(&mut self, calls: u64, failures: u64, interrupted: u64) {
        let n = calls.saturating_sub(interrupted);
        if n == 0 {
            return;
        }
        let success = n.saturating_sub(failures);
        let shift = (success as f64 - 0.85 * n as f64) / (n as f64 + 4.);
        self.prior((shift * 1800.).round() as i32);
        self.calls = n;
    }

    pub fn funded(self, funding: Funding) -> u32 {
        (self.score as f64 * (1. - funding.penalty())).round() as u32
    }
}

impl Fit {
    pub fn learned(history: &Experience) -> Self {
        let implement = Rating::estimate(history, false);
        let geometry = Rating::estimate(
            &Experience {
                personal: history.geometry.clone(),
                ..Default::default()
            },
            false,
        );
        let review = Rating::estimate(history, true);
        // Transfer a small amount of demonstrated performance to related
        // work without counting it as direct evidence for that activity.
        let mut assist = Rating::default();
        assist.prior((implement.score as i32 + review.score as i32 - 10000) / 8);
        Self {
            implement,
            geometry,
            review,
            assist,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poor_geometry_outcomes_outweigh_a_strong_synthetic_prior() {
        let mut history = Experience::default();
        history.personal.attempts = 30;
        history.personal.accepted = 26;
        history.personal.first_pass = 20;
        history.geometry.attempts = 4;
        history.geometry.rejected = 4;
        let mut fit = Fit::learned(&history);
        fit.geometry.prior(1500);
        assert_eq!(fit.geometry.observations, 4);
        assert!(fit.geometry.score < 4000 && fit.implement.score > 6000);
        assert!(super::super::geometry_domain("Blender"));
        assert!(!super::super::geometry_domain("art"));
    }

    #[test]
    fn evidence_overtakes_specialties_and_regressions_change_the_order() {
        let mut history = Experience::default();
        let mut initial = Fit::learned(&history);
        initial.implement.prior(900);
        history.personal = Stats {
            attempts: 6,
            accepted: 6,
            first_pass: 5,
            reviews: 4,
            accurate: 0,
            ..Stats::default()
        };
        let mut learned = Fit::learned(&history);
        learned.implement.prior(-900);
        assert!(learned.implement.score > initial.implement.score);
        assert!(learned.review.score < initial.review.score);
        history.personal.accepted = 1;
        history.personal.first_pass = 1;
        history.personal.reopened = 5;
        assert!(Fit::learned(&history).implement.score < initial.implement.score);
        let mut alternate = Rating::default();
        alternate.reliability(8, 0, 8);
        assert_eq!(alternate, Rating::default());
        alternate.reliability(8, 7, 0);
        assert!(alternate.score < Rating::default().score);
    }
}
