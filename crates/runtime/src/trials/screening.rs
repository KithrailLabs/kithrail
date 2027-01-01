//! Local screening is independent of project report sharing. Keep the warning
//! by immutable weights even if the suite version, file name or tag changes.
use super::*;

fn warning(hash: &str) -> String {
    format!("native-review-warning/v1/{hash}")
}

#[derive(Serialize, Deserialize)]
pub(super) struct ReviewWarning {
    suite: Id,
    score: Score,
    observed: Option<u64>,
    cleared: Option<u64>,
    conditions: Option<LocalConditions>,
}

#[derive(Serialize, Deserialize)]
struct LocalConditions {
    runtime: String,
    arch: String,
    threads: u16,
    license: String,
}

impl Runtime {
    pub(super) fn review_warning(&self, hash: &str) -> Result<Option<ReviewWarning>> {
        let saved = self.db.local::<ReviewWarning>(&warning(hash))?;
        if saved.as_ref().is_some_and(|w| w.cleared.is_none()) {
            return Ok(saved);
        }
        // A cleared warning supersedes legacy data. A current unsafe or
        // inconsistent result still blocks, even without a matching warning.
        let legacy = saved.is_none().then(|| probes::legacy_key(hash));
        for key in std::iter::once(probes::key(hash)).chain(legacy) {
            if let Some(scores) = self.db.local::<Scores>(&key)?
                && let Some(score) = scores.get(&Skill::Review)
                && (score.unsafe_approval || !score.consistent(Skill::Review))
            {
                return Ok(Some(ReviewWarning {
                    suite: probes::suite().into(),
                    score: *score,
                    observed: None,
                    cleared: None,
                    conditions: None,
                }));
            }
        }
        Ok(saved)
    }

    pub(super) fn private_review_hold(&self, hash: &str) -> Result<bool> {
        Ok(self
            .review_warning(hash)?
            .is_some_and(|w| w.cleared.is_none()))
    }

    pub(super) fn with_local_warnings(
        &self,
        mut holds: ModelHolds,
        models: &[kithrail_inference::Model],
    ) -> Result<ModelHolds> {
        for model in models {
            if self.private_review_hold(&model.sha256)? {
                holds.private_warnings.insert(model.sha256.clone());
            }
        }
        Ok(holds)
    }

    pub(super) fn record_worker(
        &self,
        config: &WorkerConfig,
        skill: Skill,
        score: Score,
        changes: &[(&str, Value)],
    ) -> Result<()> {
        let model = config.model_spec()?;
        let observation_key = review_gate::observation_key(&model.sha256);
        let mut writes = changes.to_vec();
        if skill == Skill::Review {
            writes.push((
                observation_key.as_str(),
                json!(self.observation(config, &score)?),
            ));
        }
        self.save_screen(
            &model.sha256,
            skill,
            score,
            Some(LocalConditions {
                runtime: format!("mistralrs-0.8.1-cpu-{}", env!("CARGO_PKG_VERSION")),
                arch: std::env::consts::ARCH.into(),
                threads: config.threads.clamp(1, 2),
                license: model.license,
            }),
            &writes,
        )
    }

    #[cfg(test)]
    pub(super) fn record_screen(&self, hash: &str, skill: Skill, score: Score) -> Result<()> {
        self.save_screen(hash, skill, score, None, &[])
    }

    fn save_screen(
        &self,
        hash: &str,
        skill: Skill,
        score: Score,
        conditions: Option<LocalConditions>,
        changes: &[(&str, Value)],
    ) -> Result<()> {
        ensure!(
            valid_hash(hash) && score.cases.is_some() && score.consistent(skill),
            "invalid native trial score"
        );
        let key = probes::key(hash);
        let mut scores: Scores = self.db.local(&key)?.unwrap_or_default();
        scores.insert(skill, score);
        let warning_key = warning(hash);
        let mut writes = vec![(key.as_str(), json!(scores))];
        writes.extend_from_slice(changes);
        if skill == Skill::Review {
            let item = if score.unsafe_approval {
                Some(ReviewWarning {
                    suite: probes::suite().into(),
                    score,
                    observed: Some(now()),
                    cleared: None,
                    conditions,
                })
            } else {
                self.review_warning(hash)?
            };
            if let Some(mut entry) = item {
                if score.adequate() {
                    entry.cleared.get_or_insert_with(now);
                }
                writes.push((warning_key.as_str(), json!(entry)));
            }
        }
        self.db.set_local_batch(&writes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use probes::ProbeResult::{Miss, Pass, UnsafeApproval};

    #[tokio::test]
    async fn only_current_native_scores_cover_a_gap_or_qualify_a_review() -> Result<()> {
        use super::super::tests::{policy, trial_node};
        let (_home, rt, p) = trial_node()?;
        let mut s = rt.settings();
        s.bindings.get_mut("local").unwrap().skills = ["classify".into()].into();
        rt.configure(s)?;
        let s = rt.settings();
        let binding = &s.bindings["local"];
        let Endpoint::Local { worker } = &binding.endpoint else {
            unreachable!()
        };
        let model = worker.model_spec()?;
        let hash = &model.sha256;
        rt.state.lock().health.free_mib =
            u64::from(s.contribution.min_free_mib) + u64::from(model.ram_mib);
        let agent = prompts::agent(
            &s.projects[&p].scoped(binding),
            &rt.db.identity().id(),
            prompts::connection_profile(&prompts::sample_profile("Local").to_string())?,
        )?;
        rt.db.append(&p, Action::Profile { agent })?;
        let v = rt.access(&p)?;
        let choose = || rt.trial_next(&v, &s, &History::default(), &policy());
        let fit = || -> Result<Fit> {
            let mut fit = Fit::default();
            rt.apply_trial_scores(hash, &mut fit)?;
            Ok(fit)
        };
        let ready = || rt.review_readiness(worker, &ModelHolds::default());
        let good = Score {
            cases: Some([Pass; 6]),
            correct: 6,
            ..Default::default()
        };
        let previous = Scores::from([(Skill::Classify, good), (Skill::Review, good)]);
        let key = probes::key(hash);
        for component in [
            std::env::consts::OS,
            std::env::consts::ARCH,
            env!("CARGO_PKG_VERSION"),
        ] {
            let other = key.replace(&format!("/{component}/"), "/other/");
            assert_ne!(key, other);
            rt.db.set_local(&other, &previous)?;
        }
        rt.db.set_local(&probes::legacy_key(hash), &previous)?;
        // Even a matching review observation cannot upgrade an old score.
        rt.db.set_local(
            &review_gate::observation_key(hash),
            &rt.observation(worker, &good)?,
        )?;
        assert_eq!(fit()?, Fit::default());
        assert!(matches!(choose()?, Next::Baseline(Skill::Classify, _)));
        assert!(!ready()?.qualified);

        rt.record_worker(worker, Skill::Classify, good, &[])?;
        assert!(fit()?.classify.score > Fit::default().classify.score);
        assert!(matches!(choose()?, Next::Covered));
        assert!(!ready()?.qualified);
        rt.record_worker(worker, Skill::Review, good, &[])?;
        assert!(ready()?.qualified);

        let machine = rt.db.local::<Machine>("machine/profile/v1")?.unwrap();
        rt.db
            .record_hardware_change("machine/profile/v1", &machine, false)?;
        assert_eq!(fit()?, Fit::default());
        assert!(matches!(choose()?, Next::Baseline(Skill::Classify, _)));
        assert!(!ready()?.qualified);
        assert_eq!(
            rt.db.local::<Scores>(&probes::legacy_key(hash))?,
            Some(previous)
        );
        Ok(())
    }

    #[test]
    fn unsafe_reviews_survive_score_migration_and_host_replacement() -> Result<()> {
        let (_home, rt, _) = super::super::tests::trial_node()?;
        let hash = digest(&"weights");
        let failed = Score {
            cases: Some([UnsafeApproval, Pass, Pass, Pass, Pass, Pass]),
            correct: 5,
            unsafe_approval: true,
            ..Default::default()
        };
        let good = Score {
            cases: Some([Pass; 6]),
            correct: 6,
            ..Default::default()
        };
        let scores = Scores::from([(Skill::Review, failed)]);
        rt.db.set_local(&probes::legacy_key(&hash), &scores)?;
        assert!(rt.private_review_hold(&hash)?);
        rt.record_screen(&hash, Skill::Plan, good)?;
        assert!(rt.private_review_hold(&hash)?);
        rt.record_screen(&hash, Skill::Review, good)?;
        assert!(!rt.private_review_hold(&hash)?);

        // A direct current score without its warning is still a hold.
        rt.db.set_local(&probes::key(&hash), &scores)?;
        assert!(rt.private_review_hold(&hash)?);
        rt.record_screen(&hash, Skill::Review, failed)?;
        let machine = rt.db.local::<Machine>("machine/profile/v1")?.unwrap();
        rt.db
            .record_hardware_change("machine/profile/v1", &machine, true)?;
        assert!(rt.db.local::<Scores>(&probes::key(&hash))?.is_none());
        assert!(rt.private_review_hold(&hash)?);
        let warning = rt.review_warning(&hash)?.unwrap();
        assert!(warning.observed.is_some() && warning.cleared.is_none());
        assert_eq!(warning.score, failed);
        Ok(())
    }

    #[test]
    fn local_warning_survives_a_different_skill_and_only_a_passing_review_clears_it() -> Result<()>
    {
        let (root, rt, p) = super::super::tests::trial_node()?;
        let v = rt.access(&p)?;
        let catalog = kithrail_inference::catalog()?;
        let hash = &catalog[0].sha256;
        let model = &catalog[0].name;
        let cached = {
            // Only the smallest model fits. The UI fixture uses a local
            // cache entry without downloading, opening or running weights.
            let mut state = rt.state.lock();
            state.health.total_mib = u64::from(state.settings.contribution.min_free_mib)
                + u64::from(state.settings.limits().guest.memory_mib)
                + u64::from(catalog[0].ram_mib);
            let binding = state.settings.bindings.get_mut("local").unwrap();
            let Endpoint::Local { worker } = &mut binding.endpoint else {
                unreachable!()
            };
            worker.weights = root.path().join(&catalog[0].file);
            std::fs::File::create_new(&worker.weights)?
        };
        let installed = || -> Result<bool> {
            Ok(rt.dashboard(Some(&p))?["installed"]
                .as_array()
                .context("missing model inventory")?
                .iter()
                .any(|m| m.as_str() == Some(model.as_str())))
        };
        // A truncated binding cannot substitute for a missing copy.
        if !crate::doctor::weight_present(&rt.model_storage(&catalog[0])?, &catalog[0]) {
            assert!(!installed()?);
        }
        // A sparse file supplies a size hint without real weights.
        cached.set_len(catalog[0].bytes)?;
        assert!(installed()?);
        let shown = || -> Result<bool> {
            Ok(rt.dashboard(Some(&p))?["recommendations"]
                .as_array()
                .context("missing capability gap panel")?
                .iter()
                .any(|m| m["name"].as_str() == Some(model.as_str())))
        };
        assert!(shown()?);
        let good = Score {
            cases: Some([Pass; 6]),
            correct: 6,
            ..Default::default()
        };
        let weak = Score {
            cases: Some([Pass, Pass, Pass, Pass, Miss, Miss]),
            correct: 4,
            ..Default::default()
        };
        let failed = (0..6)
            .find_map(|index| {
                let mut cases = [Miss; 6];
                cases[index] = UnsafeApproval;
                let candidate = Score {
                    cases: Some(cases),
                    correct: 0,
                    unsafe_approval: true,
                    ..Default::default()
                };
                candidate.consistent(Skill::Review).then_some(candidate)
            })
            .unwrap();
        rt.record_screen(hash, Skill::Review, failed)?;
        rt.record_screen(hash, Skill::Plan, good)?;
        assert!(rt.private_review_hold(hash)?);
        assert!(rt.model_holds(&v)?.reason(hash).is_some());
        assert!(!shown()?);
        assert!(
            rt.trial_summary(&v, &rt.settings(), &catalog)?
                .1
                .reason(hash)
                .is_some()
        );
        assert!(rt.model_holds(&v)?.reason(&catalog[1].sha256).is_none());
        assert!(v.trials.is_empty());
        rt.record_screen(hash, Skill::Review, weak)?;
        assert!(rt.model_holds(&v)?.reason(hash).is_some());
        assert!(
            rt.record_screen(
                hash,
                Skill::Review,
                Score {
                    correct: 6,
                    ..Default::default()
                }
            )
            .is_err()
        );
        assert!(rt.private_review_hold(hash)?);
        rt.record_screen(hash, Skill::Review, good)?;
        assert!(!rt.private_review_hold(hash)?);
        assert!(shown()?);
        let older = rt.review_warning(hash)?.unwrap();
        assert!(older.score.unsafe_approval && older.cleared.is_some());
        assert_eq!(older.score.cases, failed.cases);
        let mut public = ModelHolds::default();
        public.warnings.insert(hash.clone());
        assert!(
            rt.with_local_warnings(public, &catalog)?
                .reason(hash)
                .is_some()
        );
        Ok(())
    }
}
