//! Companion checkout for the held subscription exercise. Model transports
//! and the cached inventory are fixtures. Selection, dispatch and the three
//! isolated executions use the runtime and its ordinary project policies.
use super::*;
use crate::trials::{ModelHolds, team::Recommendation};
use std::collections::BTreeSet;

const REQUEST: &str = "Open the east route at six";

pub(super) struct Queue {
    project: Id,
    checkout: PathBuf,
    workers: Vec<Binding>,
}

impl Queue {
    pub(super) async fn prepare(
        rt: &Arc<Runtime>,
        settings: &mut Settings,
        checkout: PathBuf,
        mut spec: ProjectSpec,
    ) -> Result<Self> {
        spec.allowed_model_licenses = Some(ModelLicenses([ModelLicense::Apache2].into()));
        let project = rt.db.create(spec.clone())?;
        let mut assignment = Assignment::new(spec).with_validation();
        assignment.roots.insert("demo".into(), checkout.clone());
        submit(&rt.db, &project, "route", REQUEST, Priority::Directed)?;
        rt.control(Control::Plan {
            project: project.clone(),
            objective: "route".into(),
            revision: 1,
            tasks: vec![Work {
                key: "east".into(),
                title: REQUEST.into(),
                domain: "code".into(),
                criteria: vec!["The east train opens at six".into()],
                depends: vec![],
                risk: Risk::Routine,
                needs: Needs::default(),
            }],
        })
        .await?;
        rt.control(Control::Pause {
            project: Some(project.clone()),
            paused: true,
        })
        .await?;

        // Simulate a cache containing just the local review-capable models.
        // Do not download weights or consult the machine's actual cache.
        let models = kithrail_inference::catalog()?
            .into_iter()
            .filter(|m| m.skills.iter().any(|s| s == "review"))
            .collect::<Vec<_>>();
        let installed = models.iter().map(|m| m.name.clone()).collect::<Vec<_>>();
        let policy = rt.db.charter(&project)?;
        let choose = |view: &View| {
            rt.recommend_team(Recommendation {
                view,
                policy: policy.current(),
                settings,
                holds: &ModelHolds::default(),
                health: &volunteers::reading(600),
                links: &Map::new(),
                fit: &Map::new(),
                history: &Map::new(),
                installed: &installed,
                models: &models,
                compatible: true,
            })
        };
        let view = rt.db.view(&project)?;
        let mut restricted = view.clone();
        restricted.spec.allowed_model_licenses = Some(ModelLicenses([ModelLicense::Mit].into()));
        let blocked = choose(&restricted)?;
        assert_eq!(blocked["picks"], json!([]));
        assert!(blocked["problem"].as_str().unwrap().contains("license"));
        let selected = choose(&view)?;
        assert_eq!(selected["download_bytes"], 0);
        let picks = selected["picks"]
            .as_array()
            .context("local recommendations missing")?;
        let mut workers = Vec::new();
        let mut needs_author = true;
        for pick in picks.iter().take(3) {
            let model = models
                .iter()
                .find(|m| pick["model"] == m.name)
                .context("unknown local recommendation")?;
            let role = if needs_author && model.skills.iter().any(|s| s == "implement") {
                needs_author = false;
                "implement"
            } else {
                "review"
            };
            let mut binding = local(&project, &[role]);
            binding.id = model.name.clone();
            binding.model = model.name.clone();
            binding.family = model.family.clone();
            binding.context = model.context;
            let Endpoint::Local { worker } = &mut binding.endpoint else {
                unreachable!()
            };
            worker.model = model.name.clone();
            coverage::register(&rt.db, &project, &assignment, &binding)?;
            assert!(
                settings
                    .bindings
                    .insert(binding.id.clone(), binding.clone())
                    .is_none()
            );
            workers.push(binding);
        }
        ensure!(
            workers.len() == 3 && !needs_author,
            "need a local author and two reviewers"
        );
        settings.projects.insert(project.clone(), assignment);
        Ok(Self {
            project,
            checkout,
            workers,
        })
    }

    pub(super) fn install(&self, adapters: &mut Map<Arc<dyn Provider>>) {
        for binding in &self.workers {
            adapters.insert(
                binding.id.clone(),
                Arc::new(Scripted {
                    binding: binding.clone(),
                    name: "Fixture Worker".into(),
                }),
            );
        }
    }

    pub(super) async fn finish(&self, rt: &Arc<Runtime>, held: &str) -> Result<()> {
        let project = &self.project;
        let before = rt.db.view(project)?;
        let waiting = rt.db.view(held)?;
        assert_ne!(project, held);
        assert_eq!(before.spec.name, waiting.spec.name);
        assert_eq!(before.objectives["route"].title, REQUEST);
        assert_ne!(waiting.objectives["route"].title, REQUEST);
        assert!(before.paused && before.attempts.is_empty() && !waiting.paused);
        assert!(rt.dashboard(Some(project))?["subscription_holds"]["planning"]["route"].is_null());
        rt.control(Control::Pause {
            project: Some(project.clone()),
            paused: false,
        })
        .await?;
        for step in ["Implementing", "Validating", "Reviewing", "Reviewing"] {
            next_job(rt, project, step).await?;
        }
        let complete = rt.db.view(project)?;
        let winner = complete
            .winner(&task_id("route", 1, "east"))
            .context("missing verified local proposal")?;
        rt.verify(&complete, winner)?;
        assert_eq!(winner.authors.len(), 1);
        assert_eq!(winner.reviews.len(), 2);
        assert!(winner.reviews.keys().all(|id| !winner.authors.contains(id)));
        assert!(
            winner
                .authors
                .iter()
                .chain(winner.reviews.keys())
                .all(|id| {
                    let agent = &complete.agents[id];
                    agent.provider == "local" && self.workers.iter().any(|b| b.model == agent.model)
                })
        );
        let proofs = winner
            .findings()
            .map(|(finding, _)| {
                assert!(finding.passed && finding.check == "arrivals");
                &finding.proof
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(proofs.len(), 3);
        let change = rt.load_change(&complete, winner)?;
        assert_eq!(change.changes.len(), 1);
        let edit = &change.changes[0];
        assert_eq!(edit.path, "src/east.sh");
        assert_eq!(edit.bytes()?.unwrap(), b"echo six\n");
        assert_eq!(
            std::fs::read(self.checkout.join(&edit.path))?,
            b"echo eight\n"
        );
        assert!(git(&self.checkout, &["status", "--porcelain"])?.is_empty());
        assert!(complete.publication_order.is_empty());
        let usage = rt.db.generation_stats(project)?;
        assert!(!usage.is_empty() && usage.iter().all(|sample| sample.provider == "local"));
        assert_eq!(digest(&waiting), digest(&rt.db.view(held)?));
        Ok(())
    }
}
