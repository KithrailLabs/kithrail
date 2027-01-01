//! One explicit selection, one transaction and one shared account.
//! The account may offer more models than this device can currently enroll.
use super::*;

#[derive(Serialize)]
pub(super) struct Offer {
    fingerprint: Id,
    eligible: Vec<String>,
    blocked: Map<String>,
    additions: usize,
    remaining: usize,
}

#[derive(Default)]
pub(super) struct Introductions {
    pub pending: Vec<String>,
    pub reenroll: Vec<String>,
}

impl Offer {
    pub(super) fn new(
        settings: &Settings,
        source: &Source,
        catalog: &Catalog,
        terms: Option<&Payment>,
    ) -> Result<Self> {
        source.check()?;
        ensure!(catalog.provider == source.provider, "provider mismatch");
        let mut eligible = Vec::new();
        let mut blocked = Map::new();
        let mut additions = 0;
        for model in &catalog.models {
            if let Some(meta) = &catalog.cursor {
                if matches!(terms, Some(Payment::HardCap { .. })) && meta.expires_at.is_some() {
                    blocked.insert(
                        model.id.clone(),
                        "Browser logins permit included work only".into(),
                    );
                    continue;
                }
                if !matches!(terms, Some(Payment::HardCap { .. }))
                    && (!meta.personal || meta.binding.is_none())
                {
                    blocked.insert(
                        model.id.clone(),
                        "A current adapter and a personal SDK key are required for included use"
                            .into(),
                    );
                    continue;
                }
            }
            if source.provider == "cursor"
                && !matches!(terms, Some(Payment::HardCap { .. }))
                && !kithrail_providers::cursor_first_party(&model.id)
            {
                blocked.insert(
                    model.id.clone(),
                    "Outside the included first-party list".into(),
                );
                continue;
            }
            let prior = settings
                .bindings
                .values()
                .find(|b| b.model == model.id && b.endpoint.kind() == source.provider);
            if let Some(b) = prior {
                let reason = if b.disabled {
                    Some("Disabled on this device")
                } else if b.payment.account() != Some(&source.account) {
                    Some("Already assigned through another account")
                } else {
                    None
                };
                if let Some(message) = reason {
                    blocked.insert(model.id.clone(), message.into());
                    continue;
                }
            } else {
                additions += 1;
            }
            eligible.push(model.id.clone());
        }
        // Exclude usage readings. A change in a percentage is expected
        // between discovery and confirmation. A change in authority is not.
        let fingerprint = digest(&(
            "provider-catalog/v1",
            &source.provider,
            &source.account,
            &catalog.models,
            &eligible,
            &blocked,
        ));
        let fingerprint = match &catalog.cursor {
            Some(meta) => digest(&(
                "cursor-catalog/v1",
                fingerprint,
                &meta.binding,
                meta.expires_at,
                meta.personal,
            )),
            None => fingerprint,
        };
        Ok(Self {
            fingerprint,
            eligible,
            blocked,
            additions,
            remaining: MAX_BINDINGS.saturating_sub(settings.bindings.len()),
        })
    }

    /// The dashboard can show which models need an invocation without
    /// exposing a profile from an unrelated project.
    pub(super) fn introductions(&self, db: &Store, source: &Source) -> Result<Introductions> {
        let mut plan = Introductions::default();
        let registry = crate::incarnation::Registry::load(db)?;
        for model in &self.eligible {
            let Some(id) =
                registry.account_agent(db.identity(), &source.provider, model, &source.account)
            else {
                // A signed v1 foreground introduction cannot be replayed as a
                // fresh identity. Only a new grant can assign a generation.
                plan.pending.push(model.clone());
                plan.reenroll.push(model.clone());
                continue;
            };
            if !db
                .local::<Profile>(&workflow::profile_key(&id))?
                .is_some_and(|p| prompts::full_name(&p.name))
            {
                if id != Agent::identity(&db.identity().id(), &source.provider, model) {
                    plan.reenroll.push(model.clone());
                }
                plan.pending.push(model.clone());
            }
        }
        Ok(plan)
    }
}

impl Runtime {
    pub(super) fn grant_selection(
        settings: &mut Settings,
        view: &View,
        trusted: bool,
        endpoint: Endpoint,
        catalog: &Catalog,
        payment: Payment,
        opts: &ProviderSetup,
    ) -> Result<()> {
        let Some(approved) = &opts.approved_catalog else {
            ensure!(
                !opts.model.is_empty(),
                "select a model or confirm the catalog"
            );
            return Self::grant_provider(settings, view, trusted, endpoint, catalog, payment, opts);
        };
        let offer = Offer::new(settings, &opts.source, catalog, Some(&payment))?;
        ensure!(
            *approved == offer.fingerprint,
            "model availability changed. Review the refreshed list before connecting"
        );
        if !opts.model.is_empty() {
            // The desktop also pins the account and current key lifetime
            // when selecting just one reviewed Cursor model.
            ensure!(
                catalog.cursor.is_some() && offer.eligible.contains(&opts.model),
                "choose one selection mode"
            );
            return Self::grant_provider(settings, view, trusted, endpoint, catalog, payment, opts);
        }
        ensure!(
            !offer.eligible.is_empty(),
            "no eligible models for this account"
        );
        ensure!(
            offer.additions <= offer.remaining,
            "not enough model slots on this device. Select one model or free capacity first"
        );
        if opts.screenshots || opts.skills.contains("visual") {
            ensure!(
                (opts.screenshots && opts.skills.is_empty() || opts.skills.contains("review"))
                    && opts.source.provider != "cursor"
                    && catalog
                        .models
                        .iter()
                        .any(|m| m.images && !offer.blocked.contains_key(&m.id)),
                "no selected reviewer can inspect screenshots"
            );
        }
        // Build the complete configuration privately. No partial assignments
        // or allowances may survive a stale login or a denied role.
        let mut next = settings.clone();
        let mut selection = opts.clone();
        selection.approved_catalog = None;
        for model in &catalog.models {
            if offer.blocked.contains_key(&model.id) {
                continue;
            }
            selection.model.clone_from(&model.id);
            selection.skills.clone_from(&opts.skills);
            selection.screenshots = opts.screenshots && model.images;
            if !model.images {
                selection.skills.remove("visual");
            }
            Self::grant_provider(
                &mut next,
                view,
                trusted,
                endpoint.clone(),
                catalog,
                payment.clone(),
                &selection,
            )?;
        }
        *settings = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
