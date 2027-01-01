//! One local recovery turn for an unusable structured discovery reply.
//! Only previously registered free local models can substitute. The
//! rejected text itself is never persisted or passed to another model.
use super::discovery::Outcome;
use super::*;
use kithrail_providers::{Binding, Endpoint};
use std::collections::BTreeSet;

pub(super) fn key(project: &str) -> String {
    format!("maintenance-alternate/v1/{project}")
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Alternate {
    basis: Id,
    scope: Id,
    permitted: BTreeSet<Id>,
}

pub(crate) enum Slot {
    Initial,
    Another(Alternate),
    Used,
}

fn weights(binding: &Binding) -> Option<Id> {
    if !matches!(binding.payment, Payment::Free) || binding.disabled {
        return None;
    }
    let Endpoint::Local { worker } = &binding.endpoint else {
        return None;
    };
    let hash = worker.model_spec().ok()?.sha256;
    valid_hash(&hash).then_some(hash)
}

fn token(agent: &str, binding: &Binding, hash: &str) -> Id {
    digest(&("local-discovery-recovery/v1", agent, binding, hash))
}

impl Slot {
    pub(crate) fn accepts(&self, agent: &str, binding: &Binding) -> bool {
        match self {
            Self::Initial => true,
            Self::Used => false,
            Self::Another(prior) => weights(binding)
                .is_some_and(|hash| prior.permitted.contains(&token(agent, binding, &hash))),
        }
    }
    pub(super) fn pending(&self) -> bool {
        matches!(self, Self::Another(_))
    }
}

impl Runtime {
    /// Snapshot only workers already assigned and registered on this node.
    /// Normal scheduling still checks current access, license, limits,
    /// inactivity, provider availability and competing work at dispatch.
    pub(super) fn alternatives(
        &self,
        v: &View,
        basis: &str,
        first: &Binding,
        outcome: Outcome,
    ) -> Option<Alternate> {
        if !matches!(
            outcome,
            Outcome::Malformed | Outcome::InsufficientEvidence | Outcome::UnknownReference
        ) {
            return None;
        }
        let original = weights(first)?;
        let state = self.state.lock();
        let settings = &state.settings;
        let assignment = settings.projects.get(&v.project)?;
        if !assignment.covers(v) || !assignment.discover || state.offer.is_some() {
            return None;
        }
        let device = self.db.identity().id();
        let permitted = settings
            .bindings
            .values()
            .filter_map(|other| {
                let hash = weights(other)?;
                if hash == original
                    || !workflow::permitted(settings, v, other)
                    || !state.adapters.contains_key(&other.id)
                {
                    return None;
                }
                let agent = workflow::identity(&device, other);
                let known = workflow::registered(v, assignment, other, &agent)?;
                known
                    .capabilities
                    .contains("discover")
                    .then(|| token(&agent, other, &hash))
            })
            .collect::<BTreeSet<_>>();
        (!permitted.is_empty()).then(|| Alternate {
            basis: basis.into(),
            scope: v.renewal_scope(),
            permitted,
        })
    }

    pub(crate) fn discovery_slot(&self, v: &View, basis: &str) -> Result<Slot> {
        if self
            .db
            .local::<Id>(&workflow::discovery_key(&v.project))?
            .as_deref()
            != Some(basis)
        {
            return Ok(Slot::Initial);
        }
        let prior = self
            .db
            .local::<Option<Alternate>>(&key(&v.project))?
            .flatten();
        Ok(match prior {
            Some(alt)
                if alt.basis == basis
                    && alt.scope == v.renewal_scope()
                    && !alt.permitted.is_empty() =>
            {
                Slot::Another(alt)
            }
            _ => Slot::Used,
        })
    }

    /// Consume the extra turn just before generation. A process crash or
    /// overlapping job cannot turn a damaged reply into repeated inference.
    pub(crate) fn reserve_discovery(
        &self,
        v: &View,
        basis: &str,
        agent: &str,
        binding: &Binding,
    ) -> Result<bool> {
        let slot = self.discovery_slot(v, basis)?;
        ensure!(
            slot.accepts(agent, binding),
            "this worker has no discovery attempt left"
        );
        if let Slot::Another(prior) = slot {
            ensure!(
                self.db
                    .consume_local(&key(&v.project), &serde_json::to_value(prior)?)?,
                "the local discovery retry has already been consumed"
            );
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::local;
    use kithrail_identity::Identity;

    fn second_local(first: &Binding) -> Binding {
        let mut second = first.clone();
        second.id = "other".into();
        second.model = "qwen3-4b-q4".into();
        let Endpoint::Local { worker } = &mut second.endpoint else {
            unreachable!()
        };
        worker.model = second.model.clone();
        worker.weights.set_file_name("other-test-only.gguf");
        second
    }

    #[test]
    fn only_a_previously_approved_free_alternate_can_recover_an_unusable_suggestion() -> Result<()>
    {
        let root = tempfile::tempdir()?;
        let db = Store::open(root.path().join("profile"), Identity::generate())?;
        let spec = ProjectSpec::observe("Guide", "Document weekday departures.");
        let project = db.create(spec.clone())?;
        let rt = Runtime::new(db.clone(), root.path().into(), None)?;
        let first = local(&project, &["draft", "discover"]);
        let second = second_local(&first);
        let mut assignment = Assignment::new(spec);
        assignment.discover = true;
        rt.configure(Settings {
            contribution: Contribution {
                enabled: true,
                ..Default::default()
            },
            projects: Map::from([(project.clone(), assignment.clone())]),
            bindings: Map::from([
                (first.id.clone(), first.clone()),
                (second.id.clone(), second.clone()),
            ]),
            ..Settings::default()
        })?;
        let register = |b: &Binding, presentation: &str| -> Result<Id> {
            let profile =
                prompts::connection_profile(&prompts::sample_profile(presentation).to_string())?;
            let agent = prompts::agent(&assignment.scoped(b), &db.identity().id(), profile)?;
            let id = agent.id();
            db.append(&project, Action::Profile { agent })?;
            Ok(id)
        };
        let author = register(&first, "Testing")?;
        let view = db.view(&project)?;
        let basis = view
            .maintenance_basis(now())
            .context("initial maintenance")?;
        assert!(
            rt.alternatives(&view, &basis, &first, Outcome::Malformed)
                .is_none()
        );
        let other = register(&second, "Checking")?;
        let view = db.view(&project)?;
        for reason in [Outcome::NoGap, Outcome::OutsidePolicy, Outcome::Rejected] {
            assert!(rt.alternatives(&view, &basis, &first, reason).is_none());
        }
        for reason in [
            Outcome::Malformed,
            Outcome::InsufficientEvidence,
            Outcome::UnknownReference,
        ] {
            assert!(rt.alternatives(&view, &basis, &first, reason).is_some());
        }
        let mut charged = first.clone();
        charged.payment = Payment::HardCap {
            account: "offline".into(),
            non_reloading: true,
            ceiling_micros: 1,
            calls_per_statement: 1,
            expires: now() + 120,
        };
        assert!(
            rt.alternatives(&view, &basis, &charged, Outcome::Malformed)
                .is_none()
        );
        let records = db.record_ids(&project)?;
        assert!(!rt.reserve_discovery(&view, &basis, &author, &first)?);
        rt.failed_discovery(&view, &basis, Outcome::UnknownReference, Some(&first))?;
        assert_eq!(rt.maintenance_status(&view)?["alternate"], true);
        drop(rt);
        let fresh = Runtime::new(db.clone(), root.path().into(), None)?;
        let slot = fresh.discovery_slot(&view, &basis)?;
        assert!(!slot.accepts(&author, &first));
        assert!(!slot.accepts(&other, &first));
        assert!(!slot.accepts(&author, &second));
        assert!(!slot.accepts(&other, &charged));
        assert!(slot.accepts(&other, &second));
        let mut revoked = second.clone();
        revoked.disabled = true;
        assert!(!slot.accepts(&other, &revoked));
        let mut changed = view.clone();
        changed.epoch += 1;
        assert!(
            !fresh
                .discovery_slot(&changed, &basis)?
                .accepts(&other, &second)
        );
        assert!(
            fresh
                .reserve_discovery(&view, &basis, &author, &first)
                .is_err()
        );
        assert!(fresh.reserve_discovery(&view, &basis, &other, &second)?);
        assert!(
            fresh
                .reserve_discovery(&view, &basis, &other, &second)
                .is_err()
        );
        fresh.failed_discovery(&view, &basis, Outcome::Malformed, None)?;
        assert_eq!(fresh.maintenance_status(&view)?["alternate"], false);
        assert!(
            !fresh
                .discovery_slot(&view, &basis)?
                .accepts(&author, &first)
        );
        assert_eq!(db.record_ids(&project)?, records);
        Ok(())
    }
}
