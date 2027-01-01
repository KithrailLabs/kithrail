//! Owner-only preview of the existing work an included allowance can resume.
//! Selecting one model changes that selection's grant, while the account
//! window covers all of its existing assignments on this device.
use super::*;

#[derive(Serialize)]
pub(super) struct Renewal {
    pub(super) revision: Id,
    assignments: Vec<ExistingGrant>,
}

#[derive(Serialize)]
struct ExistingGrant {
    project: Id,
    name: String,
    binding: Id,
    model: String,
    permissions: BTreeSet<String>,
    disabled: bool,
}

impl Authorization {
    /// After validation and generation assignment, replay just this included
    /// payment change on the old snapshot. Setup may also have changed a guest,
    /// a model or a project grant. Those require normal full invalidation.
    pub(crate) fn payment_only(&self, mut previous: Settings, next: &Settings) -> bool {
        let Payment::Included { account, .. } = &self.payment else {
            return false;
        };
        for b in previous.bindings.values_mut() {
            if b.payment.account() == Some(account.as_str()) {
                if !matches!(b.payment, Payment::Included { .. })
                    || b.endpoint.kind() != self.provider
                {
                    return false;
                }
                b.payment = self.payment.clone();
            }
        }
        previous.authority_hash() == next.authority_hash()
    }
}

impl Renewal {
    pub(super) fn preview(settings: &Settings, account: &str) -> Option<Self> {
        // Ordered maps and sets make repeat inspections stable. Include
        // changes to an approved specification or agent generation without
        // returning checkout paths, login metadata or endpoint details.
        let mut assignments = Vec::new();
        let mut models = Vec::new();
        let mut scopes = Map::new();
        for b in settings
            .bindings
            .values()
            .filter(|b| b.payment.account() == Some(account))
        {
            models.push((&b.id, b.endpoint.kind(), &b.generation, &b.payment));
            for project in &b.projects {
                let a = settings.projects.get(project);
                scopes.entry(project.clone()).or_insert_with(|| {
                    a.map(|a| (digest(&a.spec), a.discover, a.replicated_input))
                });
                assignments.push(ExistingGrant {
                    project: project.clone(),
                    name: a.map_or_else(|| project.clone(), |a| a.spec.name.clone()),
                    binding: b.id.clone(),
                    model: b.model.clone(),
                    permissions: a.map(|a| a.scoped(b).skills).unwrap_or_default(),
                    disabled: b.disabled || a.is_none(),
                });
            }
        }
        if models.is_empty() {
            return None;
        }
        let revision = digest(&(
            "included-renewal/v1",
            account,
            &models,
            &scopes,
            &assignments,
        ));
        Some(Self {
            revision,
            assignments,
        })
    }
}

impl ProviderSetup {
    pub(super) fn renew_included(&self, settings: &mut Settings, payment: &Payment) -> Result<()> {
        let source = &self.source;
        ensure!(
            matches!(payment, Payment::Included { account, overages_disabled: true, .. }
                if account == &source.account),
            "expected an included grant for the inspected account"
        );
        let current = Renewal::preview(settings, &source.account);
        ensure!(
            current.as_ref().map(|r| &r.revision) == self.approved_renewal.as_ref(),
            "review all existing assignments before renewing this shared allowance"
        );
        if current.is_some() {
            // A client that only approved a model, a project or a catalog
            // cannot revive any older grants. Check the entire set before
            // updating the private candidate configuration.
            ensure!(
                settings
                    .bindings
                    .values()
                    .filter(|b| b.payment.account() == Some(&source.account))
                    .all(|b| b.endpoint.kind() == source.provider
                        && matches!(b.payment, Payment::Included { .. })
                        && self.approved_payment.as_ref() == Some(&digest(&Some(&b.payment)))),
                "account authorization changed. Check the connection again"
            );
        }
        for b in settings
            .bindings
            .values_mut()
            .filter(|b| b.payment.account() == Some(&source.account))
        {
            b.payment = payment.clone();
        }
        Ok(())
    }
}

/// Moving to a paid account cannot turn a grant for subscription-funded
/// suggestions into permission to bill for automatic discovery.
pub(super) fn check_metered_transition(settings: &Settings, account: &str) -> Result<()> {
    for binding in settings.bindings.values().filter(|b| {
        b.payment.account() == Some(account) && matches!(b.payment, Payment::Included { .. })
    }) {
        for p in &binding.projects {
            ensure!(
                settings
                    .projects
                    .get(p)
                    .is_some_and(|a| !a.scoped(binding).skills.contains("discover")),
                "remove idle proposal permission from included assignments before enabling metered calls"
            );
        }
    }
    Ok(())
}
