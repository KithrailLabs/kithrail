//! Admission is an intersection. A project may narrow an owner's grant but
//! can never widen it. The same check runs for warm, cached and new workers.
use super::*;
use kithrail_inference::Model;
use kithrail_providers::Binding;

impl Settings {
    pub(super) fn check_model(
        &self,
        model: &Model,
        project: Option<&ProjectSpec>,
    ) -> Result<ModelLicense> {
        let license = ModelLicense::parse(&model.license)?;
        self.allowed_model_licenses
            .require(license, "This computer")?;
        if let Some(spec) = project {
            spec.require_license(license)?;
        }
        Ok(license)
    }

    pub(super) fn check_binding(&self, b: &Binding, spec: &ProjectSpec) -> Result<()> {
        if let Some(id) = b.weight_license()? {
            self.allowed_model_licenses.require(id, "This computer")?;
            spec.require_license(id)?;
        }
        Ok(())
    }

    pub(super) fn license_revision(&self) -> Id {
        digest(&("model-licenses/v1", &self.allowed_model_licenses))
    }

    pub(super) fn license_report(&self, spec: Option<&ProjectSpec>, models: &[Model]) -> Value {
        let project = spec.map(ProjectSpec::model_licenses);
        let node = &self.allowed_model_licenses;
        let permitted = ModelLicense::ALL
            .into_iter()
            .filter(|license| {
                node.0.contains(license) && project.as_ref().is_none_or(|p| p.0.contains(license))
            })
            .collect::<Vec<_>>();
        let blocked = |scope: Option<&ProjectSpec>| {
            models
                .iter()
                .filter_map(|m| {
                    self.check_model(m, scope)
                        .err()
                        .map(|err| (m.name.clone(), err.to_string()))
                })
                .collect::<Map<_>>()
        };
        json!({"defaults":ModelLicenses::default(),"supported":ModelLicense::ALL,"node":node,"project":project,"effective":permitted,
            "expected":spec.map(digest).unwrap_or_else(||self.license_revision()),
            "node_revision":self.license_revision(),"explicit":spec.is_some_and(|s|s.allowed_model_licenses.is_some()),
            "blocked":blocked(spec),"node_blocked":blocked(None)})
    }
}

impl Runtime {
    pub(super) fn license_policy(&self, project: Option<&str>) -> Result<Value> {
        let view = project.map(|p| self.access(p)).transpose()?;
        let models = ollama::LocalModels::read(&self.db)?;
        Ok(self
            .settings()
            .license_report(view.as_ref().map(|v| &v.spec), &models.models))
    }

    pub(super) async fn set_licenses(
        &self,
        project: Option<&str>,
        expected: Id,
        allowed: ModelLicenses,
    ) -> Result<Value> {
        if let Some(p) = project {
            let mut spec = self.access(p)?.spec;
            ensure!(
                digest(&spec) == expected,
                "The project changed. Review the latest model license policy."
            );
            if spec.allowed_model_licenses.as_ref() != Some(&allowed) {
                spec.allowed_model_licenses = Some(allowed);
                // Goes through the same signed publisher check and previous-spec
                // guard as any other ProjectSpec revision.
                self.event(
                    p,
                    Action::Project {
                        spec: Box::new(spec),
                        previous: Some(expected),
                    },
                )?;
                self.interrupt_obsolete(p);
                self.state.lock().interrupt_trial(Some(p));
            }
        } else {
            // Tightening a node restriction must work even if an unrelated
            // project has lost a checkout or an account needs reauthorization.
            let mut state = self.state.lock();
            ensure!(
                state.settings.license_revision() == expected,
                "These settings changed. Review this computer's current model licenses."
            );
            if state.settings.allowed_model_licenses != allowed {
                let mut updated = state.settings.clone();
                updated.allowed_model_licenses = allowed;
                self.db
                    .set_model_licenses(&updated.allowed_model_licenses)?;
                state.configuration.cancel();
                state.configuration = CancellationToken::new();
                for job in state.jobs.values() {
                    if let Some(provider) = &job.provider
                        && let Endpoint::Local { .. } = &provider.binding().endpoint
                        && !matches!(provider.binding().weight_license(),Ok(Some(id)) if updated.allowed_model_licenses.0.contains(&id))
                    {
                        job.token.cancel();
                    }
                }
                state.settings = updated;
            }
            drop(state);
            self.bump("");
        }
        // A warmed session must never outlive its original policy.
        self.trim_idle_worker(true).await;
        self.license_policy(project)
    }
}
