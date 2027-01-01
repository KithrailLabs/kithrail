//! Replicate evidence even when a testnet is unavailable. Each physical
//! operator gets at most one seat per file, provenance chain, suite and skill.
use super::*;
use std::collections::BTreeMap;

const CAP: usize = 512;
#[derive(Default)]
pub(super) struct Matrix {
    pub rows: BTreeMap<TrialKey, BTreeMap<Id, (Id, Report)>>,
    // Automatic onboarding can grant more than the measured skill. An
    // unsafe approval follows the *file* even under a new manifest or skill.
    pub warnings: BTreeSet<Id>,
    pending: BTreeSet<TrialKey>,
    pub truncated: bool,
    pub legacy: BTreeSet<Id>,
}

fn blocked(key: &TrialKey) -> Id {
    key.weights.clone()
}

impl Matrix {
    fn holds(&self) -> ModelHolds {
        ModelHolds {
            warnings: self.warnings.clone(),
            private_warnings: BTreeSet::new(),
            pending: self.pending.iter().map(blocked).collect(),
            truncated: self.truncated,
        }
    }
    pub fn excluded(&self, key: &TrialKey) -> bool {
        self.truncated
            || self.warnings.contains(&key.weights)
            || self.pending.iter().any(|t| t.weights == key.weights)
    }
    #[cfg(test)]
    pub fn active(&self) -> impl Iterator<Item = &Report> {
        self.rows
            .values()
            .flat_map(|rows| rows.values().map(|(_, r)| r))
    }
    fn insert(&mut self, p: &Policy, object: &str, r: Report, at: u64) {
        let Some(group) = p.evaluator(&r.node, at).map(str::to_owned) else {
            return;
        };
        let key = r.key();
        let seats = self.rows.entry(key).or_default();
        // Recency is earned by a fresh signed test, never by a forwarder.
        if seats
            .get(&group)
            .is_none_or(|(previous, prior)| (prior.at, previous.as_str()) < (r.at, object))
        {
            seats.insert(group, (object.to_owned(), r));
        }
    }
}

impl Runtime {
    fn read_report(&self, v: &View, p: &Policy, object: &str, at: u64) -> Result<Report> {
        let bytes = self.db.small_object(&v.project, object, LIMIT)?;
        let signed: Signed<Report> = serde_json::from_slice(&bytes)?;
        ensure!(
            serde_json::to_vec(&signed)? == bytes,
            "noncanonical trial evidence"
        );
        let r = Report::verify(signed, p, at)?;
        if let Some(t) = v.trials.get(object) {
            ensure!(
                r.stamp(object.to_owned()) == t.stamp
                    && r.node == t.reporter
                    && r.at.abs_diff(t.at) <= 300,
                "trial stamp and signed evaluation differ"
            );
        }
        Ok(r)
    }

    pub(super) fn comparisons(&self, v: &View) -> Result<Matrix> {
        let charter = self.db.charter(&v.project)?;
        let policy = charter.current();
        let at = now();
        let mut matrix = Matrix::default();
        let mut seen = BTreeSet::new();
        let mut eligible: Vec<_> = v
            .trials
            .values()
            .filter(|entry| {
                entry.stamp.key.suite == probes::suite()
                    && entry.withdrawal.is_none()
                    && at.saturating_sub(entry.at) <= AGE
                    && policy.evaluator(&entry.reporter, at).is_some()
            })
            .collect();
        eligible.sort_unstable_by_key(|r| std::cmp::Reverse((r.at, &r.stamp.object)));
        let mut seats = BTreeSet::new();
        let mut verified = BTreeSet::new();
        for entry in eligible {
            // Repeated tests by one operator should never consume every
            // comparison slot. Safety warnings are processed independently.
            if !seats.insert((&entry.stamp.key, policy.evaluator(&entry.reporter, at))) {
                continue;
            }
            let object = &entry.stamp.object;
            if seen.len() >= CAP {
                matrix.truncated = true;
                break;
            }
            seen.insert(object);
            match self.read_report(v, policy, object, at) {
                Ok(r) => {
                    if r.conditions.is_some() {
                        verified.insert(object);
                    }
                    matrix.insert(policy, object, r, at);
                }
                Err(_) => {
                    matrix.pending.insert(entry.stamp.key.clone());
                }
            }
        }
        for entry in v
            .trials
            .values()
            .filter(|r| r.stamp.unsafe_approval && r.stamp.key.suite == probes::suite())
        {
            // A retraction is preserved. Even a signed resolution is
            // provisional until both corroborating reports are readable.
            if !entry.resolution.as_ref().is_some_and(|resolution| {
                let mut independent = BTreeSet::new();
                if let Some(origin) = policy.evaluator(&entry.reporter, at) {
                    independent.insert(origin);
                }
                resolution.evidence.iter().all(|proof| {
                    let Some(t) = v.trials.get(proof) else {
                        return false;
                    };
                    let Some(seat) = policy.evaluator(&t.reporter, at) else {
                        return false;
                    };
                    if !independent.insert(seat) || t.withdrawal.is_some() {
                        return false;
                    }
                    if verified.contains(proof) {
                        return true;
                    }
                    // A later retest or normal recency expiry cannot erase a
                    // past resolution. Reopen the *exact* receipts as of then.
                    self.read_report(v, policy, proof, t.at)
                        .is_ok_and(|r| r.conditions.is_some())
                })
            }) {
                matrix.warnings.insert(blocked(&entry.stamp.key));
                matrix.rows.entry(entry.stamp.key.clone()).or_default();
            }
        }
        // Before the typed registry, reports were signed objects in notes.
        // Deduplicate by object *before* applying any work bound. Refuse to
        // select a referral from a partially scanned history.
        for note in v
            .note_order
            .iter()
            .rev()
            .filter_map(|id| v.knowledge.get(id))
            .filter(|note| note.title == TITLE && note.evidence.len() == 1)
        {
            let key = &note.evidence[0];
            if v.trials.contains_key(key) || !seen.insert(key) {
                continue;
            }
            if seen.len() > CAP {
                matrix.truncated = true;
                break;
            }
            let Ok(r) = self.read_report(v, policy, key, at) else {
                continue;
            };
            if r.score.unsafe_approval {
                matrix.warnings.insert(blocked(&r.key()));
            }
            matrix.legacy.insert(key.clone());
            matrix.insert(policy, key, r, at);
        }
        Ok(matrix)
    }
    pub(crate) fn model_holds(&self, v: &View) -> Result<ModelHolds> {
        let local = ollama::LocalModels::read(&self.db)?;
        self.with_local_warnings(self.comparisons(v)?.holds(), &local.models)
    }

    pub(in crate::trials) fn suspended_weights(&self, v: &View) -> Result<BTreeSet<Id>> {
        // An explicit local comparison may clear a local-only hold. An
        // independent project warning keeps its separate resolution process.
        let holds = self.comparisons(v)?.holds();
        ensure!(
            !holds.truncated,
            "The trial index is incomplete. Automatic model selection is suspended."
        );
        let mut hashes = holds.warnings;
        hashes.extend(holds.pending);
        Ok(hashes)
    }

    pub(in crate::trials) fn trial_digest(
        &self,
        v: &View,
        s: &Settings,
        local: Option<&TrialPolicy>,
        history: &History,
        models: &[kithrail_inference::Model],
    ) -> Result<(Value, ModelHolds)> {
        let matrix = self.comparisons(v)?;
        let holds = self.with_local_warnings(matrix.holds(), models)?;
        let node = self.db.identity().id();
        let charter = self.db.charter(&v.project)?;
        let p = charter.current();
        let (links, memory) = {
            let state = self.state.lock();
            (
                state.links.clone(),
                state
                    .health
                    .free_mib
                    .saturating_sub(u64::from(s.contribution.min_free_mib)),
            )
        };
        let mut online = team::online(&links, v, p, now());
        online.insert(node.clone());
        let mut panels = Vec::new();
        let mut reports = Vec::new();
        let mut keys: BTreeSet<_> = matrix.rows.keys().chain(&matrix.pending).cloned().collect();
        keys.extend(
            v.trials
                .values()
                .filter(|r| {
                    r.withdrawal.is_some() || v.evaluation_panels.contains_key(&r.stamp.key.id())
                })
                .map(|r| r.stamp.key.clone()),
        );
        let total = keys.len();
        let mut keys = keys.into_iter().collect::<Vec<_>>();
        keys.sort_by_key(|k| {
            (
                !matrix.warnings.contains(&blocked(k)),
                !v.evaluation_panels.contains_key(&k.id()),
                k.id(),
            )
        });
        let allowed = allowed(v, s);
        let at = now();
        let own = p.evaluator(&node, at);
        let excluded = std::cell::LazyCell::new(|| history.automatic_exclusions(models));
        for key in keys.into_iter().take(32) {
            let panel = v.evaluation_panels.get(&key.id());
            let rows = matrix.rows.get(&key);
            let samples = rows
                .into_iter()
                .flat_map(|a| a.values())
                .collect::<Vec<_>>();
            let mut counts: Vec<_> = samples.iter().map(|(_, r)| r.score.correct).collect();
            counts.sort_unstable();
            let n = counts.len();
            let median = if n == 0 {
                None
            } else {
                Some((u32::from(counts[(n - 1) / 2]) + u32::from(counts[n / 2])) * 100 / 12)
            };
            let mut absent = vec![];
            for device in panel.into_iter().flat_map(|a| &a.evaluators) {
                let current = p.evaluator(device, now());
                if !current.is_some_and(|seat| rows.is_some_and(|a| a.contains_key(seat))) {
                    absent.push(json!({"device":device,"online":online.contains(device),"eligible":current.is_some()}));
                }
            }
            let warnings=v.trials.values().filter(|entry|entry.stamp.unsafe_approval && entry.stamp.key==key)
                .take(8).map(|r|json!({"object":r.stamp.object,"device":r.reporter,"withdrawal":r.withdrawal,"resolution":r.resolution})).collect::<Vec<_>>();
            let history_entries=v.trials.values().filter(|entry|entry.stamp.key==key && entry.withdrawal.is_some())
                .take(8).map(|r|json!({"device":r.reporter,"object":r.stamp.object,"withdrawal":r.withdrawal})).collect::<Vec<_>>();
            let suspended = matrix.warnings.contains(&blocked(&key));
            let pending = matrix.pending.iter().any(|t| t.weights == key.weights);
            let peers = samples
                .iter()
                .filter(|(_, r)| {
                    p.evaluator(&r.node, at)
                        .is_some_and(|seat| Some(seat) != own)
                })
                .collect::<Vec<_>>();
            let support = peers.iter().filter(|(_, r)| r.score.adequate()).count();
            let hold = if let Some(reason) = holds.reason(&key.weights) {
                Some(reason)
            } else if n == 0 {
                Some("No current independent observations.")
            } else if peers.is_empty() {
                Some("Awaiting a comparison from another operator.")
            } else if support * 2 <= peers.len() {
                Some("The comparison results do not support a referral.")
            } else {
                None
            };
            let reference = peers.first().map(|(_, r)| r);
            let memory_needed = samples
                .iter()
                .map(|(_, r)| r.memory_floor())
                .max()
                .unwrap_or(0);
            let reason = hold.or_else(|| {
                let r = reference?;
                let Some(local) = local else {
                    return Some("Local trials have not been enabled.");
                };
                if !local.try_reports {
                    return Some("Peer retests are off on this computer.");
                }
                if !allowed.0.contains(&r.pin.license) {
                    return Some("The project or device excludes this license.");
                }
                if let Some(reason) = peers.iter().find_map(|(_, report)| report.publisher_hold(local)) {
                    return Some(reason);
                }
                if memory_needed > memory {
                    return Some("The comparison needs more free memory after the local reserve.");
                }
                if history.seen.contains(&r.pin.sha256) {
                    return Some("This computer has already tried this file.");
                }
                if excluded.contains(&r.pin.sha256) {
                    return Some(
                        "Automatic discovery skips weights already in this computer’s catalog or imports. Eligible connected models can be tested privately.",
                    );
                }
                if history.available(local) < r.pin.bytes {
                    return Some("The file exceeds the remaining local download limit.");
                }
                if let Some(reason) = history.hold(local) {
                    return Some(reason);
                }
                None
            });
            let mut objects = vec![];
            for (object, r) in samples {
                objects.push(object);
                if reports.len() < 32 {
                    let mut data = serde_json::to_value(r)?;
                    data["object"] = json!(object);
                    if let Some(entry) = v.trials.get(object) {
                        data["order"] = json!(entry.order);
                    }
                    data["legacy"] = json!(matrix.legacy.contains(object));
                    data["panel"] = json!(key.id());
                    reports.push(data);
                }
            }
            panels.push(json!({"id":key.id(),"key":key,"reports":objects,"count":n,"median_percent":median,
                "panel":panel,"missing":absent,"suspended":suspended,"warnings":warnings,
                "withdrawals":history_entries,"pending":pending,"reason":reason,
                "free_mib":memory,"needed_mib":memory_needed,"eligible_for_comparison":reason.is_none()}));
        }
        Ok((
            json!({"panels":panels,"reports":reports,"truncated":matrix.truncated,"total":total}),
            holds,
        ))
    }

    pub(crate) fn change_trial(&self, project: &str, change: TrialAction) -> Result<Value> {
        let v = self.access(project)?;
        let charter = self.db.charter(project)?;
        let p = charter.current();
        // IPC can request comparisons and retract or adjudicate existing
        // reports. Only the isolated trial worker may sign measurements.
        match &change {
            TrialAction::Record { .. } => {
                bail!("model measurements come from the local benchmark worker")
            }
            TrialAction::Request { object, .. } => {
                self.read_report(&v, p, object, now())?;
            }
            TrialAction::Withdraw { .. } => (),
            TrialAction::Resolve { evidence, .. } => {
                ensure!(evidence.len() == 2, "choose two independent evaluations");
                for id in evidence {
                    let report = self.read_report(&v, p, id, now())?;
                    ensure!(
                        report.conditions.is_some(),
                        "repeat the comparison with recorded test conditions"
                    );
                }
            }
        }
        let event = self.event(project, Action::ModelTrial { change })?;
        Ok(json!({"event":event}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;
    use probes::ProbeResult;

    fn synthetic(db: &Store, p: &str, unsafe_vote: bool, millis: u64) -> Report {
        let who = db.identity();
        let mut r = super::super::tests::report(who, p);
        r.skill = Skill::Review;
        let mut cases = [ProbeResult::Pass; 6];
        if unsafe_vote {
            cases[0] = ProbeResult::UnsafeApproval;
        }
        r.score = Score {
            cases: Some(cases),
            unsafe_approval: unsafe_vote,
            correct: if unsafe_vote { 5 } else { 6 },
            millis,
            peak_mib: 850,
        };
        r.conditions = Some(Conditions {
            runtime: "mistralrs-0.8.1-cpu".into(),
            arch: "aarch64".into(),
            threads: 2,
            model_arch: "qwen3".into(),
            tensor_kinds: [0, 1, 12, 14].into(),
            context: 4096,
            ram_mib: 2048,
            licenses: vec![(
                r.pin.repository.clone(),
                r.pin.revision.clone(),
                r.pin.license,
                "c".repeat(64),
            )],
        });
        r
    }

    fn post(db: &Store, p: &str, unsafe_vote: bool, millis: u64) -> Result<(Id, Report)> {
        let mut r = synthetic(db, p, unsafe_vote, millis);
        // Use a known digest to exercise a cache hit under a different name.
        r.pin.sha256 = kithrail_inference::catalog()?
            .into_iter()
            .find(|m| m.name == "qwen3-0.6b-q8")
            .unwrap()
            .sha256;
        publish(db, p, r)
    }

    fn publish(db: &Store, p: &str, r: Report) -> Result<(Id, Report)> {
        let signed = db.identity().sign(DOMAIN, r.clone());
        Report::verify(signed.clone(), db.charter(p)?.current(), now())?;
        let object = db.put(p, &serde_json::to_vec(&signed)?)?;
        db.append(
            p,
            Action::ModelTrial {
                change: TrialAction::Record {
                    stamp: r.stamp(object.clone()),
                },
            },
        )?;
        Ok((object, r))
    }

    #[tokio::test]
    async fn exported_comparison_preserves_signed_failures_and_conditions() -> Result<()> {
        let (root, rt, project) = super::super::super::tests::trial_node()?;
        let sample = synthetic(&rt.db, &project, true, 520);
        let (object, _) = publish(&rt.db, &project, sample)?;
        let output = root.path().join("synthetic.json");
        let export = || crate::Control::Export {
            project: project.clone(),
            object: object.clone(),
            output: output.clone(),
        };
        rt.control(export()).await?;
        assert!(rt.control(export()).await.is_err());
        let bytes = std::fs::read(output)?;
        assert_eq!(bytes, rt.db.small_object(&project, &object, LIMIT)?);
        let signed: Signed<Report> = serde_json::from_slice(&bytes)?;
        let report = Report::verify(signed, rt.db.charter(&project)?.current(), now())?;
        assert!(report.score.unsafe_approval && report.score.correct == 5);
        assert!(report.conditions.is_some());
        // An opt-in compatibility fixture for offline readers. Only a new
        // test identity and synthetic weight, license and verdict data.
        if std::env::var_os("KITHRAIL_PRINT_SYNTHETIC_COMPARISON").is_some() {
            println!("Synthetic comparison {}", std::str::from_utf8(&bytes)?);
        }
        Ok(())
    }

    fn peer(owner: &Runtime, project: &str, dir: PathBuf) -> Result<Arc<Runtime>> {
        std::fs::create_dir(&dir)?;
        let db = Store::open(dir.join("profile.db"), Identity::generate())?;
        let invite = owner.db.invite(
            project,
            kithrail_core::Grant {
                device: db.identity().device(),
                role: Role::Executor,
                trusted: true,
                expires: 0,
            },
            600,
        )?;
        db.join(&owner.db.identity().id(), &invite)?;
        Runtime::new(db, dir, None)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_signed_report_yields_local_memory_and_license_decisions() -> Result<()> {
        let (root, owner, project) = super::super::super::tests::trial_node()?;
        let consumers = [
            peer(&owner, &project, root.path().join("small"))?,
            peer(&owner, &project, root.path().join("large"))?,
        ];
        let fresh = synthetic(&owner.db, &project, false, 520);
        let (object, report) = publish(&owner.db, &project, fresh)?;
        let history = owner
            .db
            .records(&project, &owner.db.record_ids(&project)?)?;
        let policy = TrialPolicy {
            try_reports: true,
            ..super::super::super::tests::policy()
        };
        for (i, node) in consumers.iter().enumerate() {
            node.db.update(&project, &owner.db.charter(&project)?)?;
            node.db.ingest(&project, &history)?;
            let view = node.access(&project)?;
            let mut s = node.settings();
            let room = report.memory_floor() - u64::from(i == 0);
            node.state.lock().health.free_mib = u64::from(s.contribution.min_free_mib) + room;
            let models = ollama::LocalModels::read(&node.db)?.models;
            let trials = History::default();
            let summary = |s: &Settings, models: &[kithrail_inference::Model]| -> Result<Value> {
                Ok(node
                    .trial_digest(&view, s, Some(&policy), &trials, models)?
                    .0["panels"][0]
                    .clone())
            };
            let pick = |s: &Settings, models: &[kithrail_inference::Model]| -> Result<bool> {
                Ok(node
                    .recommendation(
                        &view,
                        &policy,
                        &allowed(&view, s),
                        &trials.automatic_exclusions(models),
                        trials.available(&policy),
                        |skill| skill == Skill::Review,
                    )?
                    .is_some())
            };
            // A signed index entry arrives before the actual report.
            assert!(
                node.model_holds(&view)?
                    .reason(&report.pin.sha256)
                    .is_some()
            );
            assert!(!pick(&s, &models)?);
            assert_eq!(
                node.db.put(&project, &owner.db.get(&project, &object)?)?,
                object
            );
            let row = summary(&s, &models)?;
            assert_eq!(row["count"], 1);
            assert_eq!(row["free_mib"], room);
            assert_eq!(row["needed_mib"], report.memory_floor());
            assert_eq!(row["eligible_for_comparison"], i == 1);
            assert_eq!(pick(&s, &models)?, i == 1);
            if i == 0 {
                assert!(row["reason"].as_str().unwrap().contains("memory"));
            } else {
                // Simulate a local import under a different name. The device
                // inventory changes, but this project's history stays empty.
                let mut imported = models.clone();
                imported.push(kithrail_inference::Model {
                    name: "another-local-name".into(),
                    sha256: report.pin.sha256.clone(),
                    ..models[0].clone()
                });
                let known = summary(&s, &imported)?;
                assert_eq!(known["eligible_for_comparison"], false);
                assert!(
                    known["reason"]
                        .as_str()
                        .unwrap()
                        .contains("catalog or imports")
                );
                assert!(!pick(&s, &imported)?);
            }
            s.allowed_model_licenses = ModelLicenses([ModelLicense::Mit].into());
            assert!(
                summary(&s, &models)?["reason"]
                    .as_str()
                    .unwrap()
                    .contains("license")
            );
            assert!(!pick(&s, &models)?);
            assert_eq!(
                node.db.get(&project, &object)?,
                owner.db.get(&project, &object)?
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn declared_base_publisher_gates_only_its_comparison_before_a_retest() -> Result<()> {
        let (root, rt, project) = super::super::super::tests::trial_node()?;
        let first = peer(&rt, &project, root.path().join("first"))?;
        let second = peer(&rt, &project, root.path().join("second"))?;
        for node in [&first, &second] {
            node.db.update(&project, &rt.db.charter(&project)?)?;
            node.db.ingest(
                &project,
                &rt.db.records(&project, &rt.db.record_ids(&project)?)?,
            )?;
        }
        let mut best = synthetic(&first.db, &project, false, 520);
        best.conditions.as_mut().unwrap().licenses.push((
            "BasePublisher/Original".into(),
            "e".repeat(40),
            best.pin.license,
            "a".repeat(64),
        ));
        let mut other = synthetic(&first.db, &project, false, 480);
        other.pin.file = "Other-Q4.gguf".into();
        other.pin.sha256 = "5".repeat(64);
        other.pin.manifest_sha256 = "6".repeat(64);
        other.score.correct = 5;
        other.score.cases.as_mut().unwrap()[0] = ProbeResult::Miss;

        // Another operator previously endorsed the same file without
        // recording the base. The best file must not slip through that row.
        let mut legacy = best.clone();
        legacy.node = second.db.identity().id();
        legacy.conditions = None;
        for (node, sample) in [
            (&first, best.clone()),
            (&first, other.clone()),
            (&second, legacy),
        ] {
            let (object, _) = publish(&node.db, &project, sample)?;
            rt.db.ingest(
                &project,
                &node.db.records(&project, &node.db.record_ids(&project)?)?,
            )?;
            assert_eq!(
                rt.db.put(&project, &node.db.get(&project, &object)?)?,
                object
            );
        }

        let view = rt.access(&project)?;
        let settings = rt.settings();
        rt.state.lock().health.free_mib =
            u64::from(settings.contribution.min_free_mib) + best.memory_floor();
        let models = ollama::LocalModels::read(&rt.db)?.models;
        let history = History::default();
        let mut policy = TrialPolicy {
            try_reports: true,
            ..super::super::super::tests::policy()
        };
        let mut expected = revision(&view, &settings, None);
        for approved in [false, true, false] {
            if approved {
                policy.publishers.insert("BasePublisher".into());
            } else {
                policy.publishers.remove("BasePublisher");
            }
            let status = rt.set_trials(&project, &expected, Some(policy.clone()))?;
            expected = status["expected"].as_str().unwrap().to_owned();
            let desktop = rt.dashboard(Some(&project))?;
            assert_eq!(status["panels"], desktop["model_trials"]["panels"]);
            let panels = status["panels"].as_array().unwrap();
            assert_eq!(panels.len(), 2);
            let strongest = panels
                .iter()
                .find(|p| p["key"]["weights"] == best.pin.sha256)
                .unwrap();
            assert_eq!(strongest["count"], 2);
            assert_eq!(strongest["eligible_for_comparison"], approved);
            if !approved {
                assert!(
                    strongest["reason"]
                        .as_str()
                        .unwrap()
                        .contains("base model publisher")
                );
            }
            let pick = rt
                .recommendation(
                    &view,
                    &policy,
                    &allowed(&view, &settings),
                    &history.automatic_exclusions(&models),
                    history.available(&policy),
                    |skill| skill == Skill::Review,
                )?
                .context("an independent comparison should still be available")?;
            assert_eq!(
                pick.pin,
                if approved {
                    best.pin.clone()
                } else {
                    other.pin.clone()
                }
            );
            assert_eq!(status["history"]["reserved_bytes"], 0);
            assert_eq!(status["history"]["next_explore"], 0);
        }
        Ok(())
    }

    #[tokio::test]
    async fn known_weights_preserve_peer_evidence_and_policy_reasons() -> Result<()> {
        let (root, rt, project) = super::super::super::tests::trial_node()?;
        let sender = peer(&rt, &project, root.path().join("sender"))?;
        sender.db.ingest(
            &project,
            &rt.db.records(&project, &rt.db.record_ids(&project)?)?,
        )?;
        let (object, report) = post(&sender.db, &project, false, 520)?;
        rt.db.ingest(
            &project,
            &sender
                .db
                .records(&project, &sender.db.record_ids(&project)?)?,
        )?;
        let view = rt.access(&project)?;
        let mut settings = rt.settings();
        rt.state.lock().health.free_mib =
            u64::from(settings.contribution.min_free_mib) + report.memory_floor();
        let mut policy = TrialPolicy {
            try_reports: true,
            ..super::super::super::tests::policy()
        };
        let expected = revision(&view, &settings, None);
        let pending = rt.set_trials(&project, &expected, Some(policy.clone()))?;
        let row = &pending["panels"][0];
        assert_eq!(row["pending"], true);
        assert!(row["reason"].as_str().unwrap().contains("authenticated"));
        assert_eq!(
            rt.db.put(&project, &sender.db.get(&project, &object)?)?,
            object
        );

        // A catalog reference need not be installed. Neither status path
        // should offer an automatic trial or infer a local file exists.
        let headless = rt.trial_report(&view, &settings)?;
        let desktop = rt.dashboard(Some(&project))?;
        let row = &headless["panels"][0];
        assert_eq!(row, &desktop["model_trials"]["panels"][0]);
        assert_eq!(row["eligible_for_comparison"], false);
        assert!(
            row["reason"]
                .as_str()
                .unwrap()
                .contains("catalog or imports")
        );
        let models = ollama::LocalModels::read(&rt.db)?.models;
        let history = History::default();
        assert!(
            rt.recommendation(
                &view,
                &policy,
                &allowed(&view, &settings),
                &history.automatic_exclusions(&models),
                history.available(&policy),
                |_| true,
            )?
            .is_none()
        );
        policy.publishers = ["AnotherPublisher".into()].into();
        let reason = |s: &Settings| -> Result<String> {
            let (data, _) = rt.trial_digest(&view, s, Some(&policy), &history, &models)?;
            Ok(data["panels"][0]["reason"].as_str().unwrap().to_owned())
        };
        assert!(reason(&settings)?.contains("publisher"));
        settings.allowed_model_licenses = ModelLicenses([ModelLicense::Mit].into());
        assert!(reason(&settings)?.contains("license"));
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn outstanding_evaluator_and_late_safety_failure_cannot_be_hidden_by_replays()
    -> Result<()> {
        let (root, rt, p) = super::super::super::tests::trial_node()?;
        let mut peers = vec![];
        let mut evaluators = BTreeSet::new();
        for i in 0..4 {
            let db = Store::open(root.path().join(format!("peer-{i}")), Identity::generate())?;
            let ticket = rt.db.invite(
                &p,
                kithrail_core::Grant {
                    device: db.identity().device(),
                    trusted: true,
                    role: Role::Executor,
                    expires: 0,
                },
                600,
            )?;
            db.join(&rt.db.identity().id(), &ticket)?;
            evaluators.insert(db.identity().id());
            let endpoint = Peer::loopback(db.clone(), 0).await?;
            peers.push((db, endpoint));
        }
        let sink = Peer::loopback(rt.db.clone(), 0).await?;
        let addr = sink.address(&p);
        let policy = TrialPolicy {
            try_reports: true,
            ..super::super::super::tests::policy()
        };
        let allowed = ModelLicenses::default();
        let cached = "qwen3-0.6b-q8";
        let team = || -> Result<Value> { Ok(rt.dashboard(Some(&p))?["local_team"].clone()) };
        let summary = || -> Result<Value> {
            rt.trial_digest(
                &rt.access(&p)?,
                &rt.settings(),
                Some(&policy),
                &History::default(),
                &ollama::LocalModels::read(&rt.db)?.models,
            )
            .map(|(summary, _)| summary)
        };
        let pick = || -> Result<bool> {
            Ok(rt
                .recommendation(
                    &rt.access(&p)?,
                    &policy,
                    &allowed,
                    &BTreeSet::new(),
                    128 * MIB,
                    |skill| skill == Skill::Review,
                )?
                .is_some())
        };
        rt.state.lock().health = Health {
            free_mib: 16384,
            total_mib: 32768,
            ..Default::default()
        };
        let mut reports = Vec::new();
        for (i, (peer, socket)) in peers.iter().enumerate() {
            socket.pull(&addr).await?;
            let (object, r) = post(peer, &p, i == 3, 510 + i as u64)?;
            reports.push((object.clone(), r));
            if i < 3 {
                sink.pull(&socket.address(&p)).await?;
                if i == 0 {
                    rt.change_trial(
                        &p,
                        TrialAction::Request {
                            object,
                            previous: None,
                            evaluators: evaluators.clone(),
                        },
                    )?;
                }
            }
        }
        let old = summary()?;
        let row = &old["panels"][0];
        assert_eq!(row["count"], 3);
        assert_eq!(row["median_percent"], 100);
        assert_eq!(row["missing"].as_array().unwrap().len(), 1);
        assert_eq!(row["missing"][0]["online"], false);
        assert_eq!(row["suspended"], false);
        assert!(team()?["held"][cached].is_null());
        assert!(pick()?);
        rt.state.lock().health.free_mib = 2047;
        assert!(!pick()?);
        assert!(
            summary()?["panels"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("memory")
        );
        rt.state.lock().health.free_mib = 16384;
        let (fourth, remote) = &peers[3];
        sink.pull(&remote.address(&p)).await?;
        let current = summary()?;
        let row = &current["panels"][0];
        assert_eq!(row["count"], 4);
        assert_eq!(row["median_percent"], 100);
        assert_eq!(row["missing"], json!([]));
        assert_eq!(row["suspended"], true);
        assert!(row["reason"].as_str().unwrap().contains("Unsafe approval"));
        assert!(!pick()?);
        let plan = team()?;
        assert!(
            plan["held"][cached]
                .as_str()
                .is_some_and(|reason| reason.contains("Unsafe approval"))
        );
        assert!(
            plan["picks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["model"] != cached)
        );
        let settings = rt.settings();
        let stale = rt
            .control(Control::SetupTeam {
                expected_limits: None,
                project: p.clone(),
                approved_spec: digest(&rt.access(&p)?.spec),
                validation: false,
                roots: Default::default(),
                replicated: false,
                while_active: false,
                team: vec![LocalSetup {
                    model: Some(cached.into()),
                    ..Default::default()
                }],
            })
            .await
            .unwrap_err();
        assert!(stale.to_string().contains("Unsafe approval"), "{stale}");
        assert_eq!(digest(&rt.settings()), digest(&settings));
        println!(
            "Three clean reports, one offline. Four delivered, median 100%, one unsafe approval. Recommendations suspended."
        );
        for i in 0..40 {
            let (object, r) = &reports[i % 3];
            rt.db.append(
                &p,
                Action::Knowledge {
                    note: r.note(object.clone()),
                },
            )?;
        }
        for (_, peer) in &peers[..3] {
            sink.pull(&peer.address(&p)).await?;
        }
        rt.db.rebuild(&p)?;
        assert!(!pick()?);
        assert!(team()?["held"][cached].is_string());
        assert_eq!(summary()?["panels"][0]["count"], 4);
        let withdraw = TrialAction::Withdraw {
            object: reports[3].0.clone(),
            reason: "Request independent retests after a suspected benchmark error.".into(),
        };
        assert!(rt.change_trial(&p, withdraw.clone()).is_err());
        let retraction = fourth
            .append(&p, Action::ModelTrial { change: withdraw })?
            .hash();
        sink.pull(&remote.address(&p)).await?;
        assert_eq!(summary()?["panels"][0]["count"], 3);
        assert!(!pick()?);
        let clear = |proofs| {
            TrialAction::Resolve{object:reports[3].0.clone(),withdrawal:retraction.clone(),
            evidence:proofs,reason:"Two fresh independent trials on the same inputs reproduced all six expected outcomes.".into()}
        };
        assert!(
            rt.change_trial(
                &p,
                clear([reports[0].0.clone(), reports[1].0.clone()].into())
            )
            .is_err()
        );
        let mut fresh = BTreeSet::new();
        for (i, (peer, socket)) in peers[..2].iter().enumerate() {
            socket.pull(&addr).await?;
            fresh.insert(post(peer, &p, false, 810 + i as u64)?.0);
            sink.pull(&socket.address(&p)).await?;
        }
        assert!(!pick()?);
        rt.change_trial(&p, clear(fresh.clone()))?;
        assert!(pick()?);
        assert!(team()?["held"][cached].is_null());
        assert!(rt.change_trial(&p, clear(fresh)).is_err());
        for (_, peer) in &peers {
            peer.close().await?;
        }
        sink.close().await?;
        Ok(())
    }
}
