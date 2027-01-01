//! A private receipt prevents repeated, idle generations for the same
//! direction. It must never become durable ahead of the proposal it covers.
use super::*;

/// Only a refusal from the signed project projection is a verdict about
/// the suggestion. A failed SQL write cannot establish poor model quality.
#[derive(Debug)]
pub struct RejectedOpportunity(String);

impl std::fmt::Display for RejectedOpportunity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub(super) fn classify(action: &Action, error: anyhow::Error) -> anyhow::Error {
    if matches!(action, Action::Opportunity { .. }) {
        let reason = RejectedOpportunity(error.to_string());
        error.context(reason)
    } else {
        error
    }
}

impl Store {
    /// Reuse the same proposal after one interrupted write. The old
    /// transaction and database lock are gone before rechecking authority.
    /// A competing commit gets the ordinary replay and duplicate checks.
    pub fn append_opportunity(
        &self,
        project: &str,
        action: Action,
        before_retry: impl FnOnce() -> Result<()>,
    ) -> Result<Record> {
        ensure!(
            matches!(action, Action::Opportunity { .. }),
            "expected a maintenance proposal"
        );
        match self.append(project, action.clone()) {
            Err(e) if e.is::<rusqlite::Error>() => {
                before_retry()?;
                self.append(project, action)
            }
            other => other,
        }
    }
}

pub fn discovery_key(project: &str) -> String {
    format!("discovery/{project}")
}

pub(super) fn mark(tx: &Connection, project: &str, basis: &str) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO local(id,data) VALUES(?1,?2)",
        params![discovery_key(project), bytes(&basis)?],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_suggestion_rolls_back_event_projection_index_and_marker_together() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("owner");
        let me = Identity::generate();
        let db = Store::open(&path, me.clone())?;
        let peer = Store::open(dir.path().join("peer"), Identity::generate())?;
        let vision = "The incoming timetable needs a weekday notice.";
        let project = db.create(ProjectSpec::observe("Guide", vision))?;
        let ticket = db.invite(
            &project,
            Grant {
                device: peer.identity().device(),
                role: Role::Contributor,
                trusted: false,
                expires: 0,
            },
            600,
        )?;
        peer.join(&me.id(), &ticket)?;
        let agent = Agent {
            generation: None,
            node: me.id(),
            provider: "local".into(),
            model: "discovery-fixture".into(),
            family: "test".into(),
            context: 8192,
            weight_license: None,
            capabilities: ["implement".into(), "discover".into()].into(),
            profile: Profile {
                name: "Test Worker".into(),
                personality: None,
                presentation: "neutral".into(),
                avatar: Avatar::default(),
            },
        };
        let agent_id = agent.id();
        db.append(&project, Action::Profile { agent })?;
        let before = db.record_ids(&project)?;
        let basis = db
            .view(&project)?
            .discovery_basis()
            .context("missing opportunity")?;
        let key = discovery_key(&project);
        let suggestion = Action::Opportunity {
            basis: basis.clone(),
            agent: agent_id,
            title: "Add the arrival notice".into(),
            reference: vision.into(),
            evidence: "Passengers need the missing weekday timetable for the concourse.".into(),
        };
        // Fail the very last insert, after signing, indexing and projection.
        db.db()?.execute_batch(
            "CREATE TEMP TRIGGER fail_marker BEFORE INSERT ON local
            WHEN NEW.id LIKE 'discovery/%'
            BEGIN SELECT RAISE(ABORT,'interrupted receipt'); END;",
        )?;
        let mut retries = 0;
        let error = db
            .append_opportunity(&project, suggestion.clone(), || {
                retries += 1;
                assert_eq!(db.record_ids(&project)?, before);
                Ok(())
            })
            .err()
            .context("write should abort")?;
        assert_eq!(retries, 1);
        assert!(!error.is::<RejectedOpportunity>());
        assert!(
            error.to_string().contains("interrupted receipt"),
            "{error:#}"
        );
        drop(db);
        let db = Store::open(&path, me.clone())?;
        assert_eq!(db.record_ids(&project)?, before);
        assert_eq!(db.local::<Id>(&key)?, None);
        assert!(db.search(&project, "concourse", 512)?.is_empty());
        assert_eq!(db.view(&project)?.discovery_basis().as_ref(), Some(&basis));
        let interrupt = "CREATE TEMP TRIGGER interrupted BEFORE INSERT ON local
            WHEN NEW.id LIKE 'discovery/%'
            BEGIN SELECT RAISE(ABORT,'interrupted receipt'); END;";
        db.db()?.execute_batch(interrupt)?;
        let stopped = db.append_opportunity(&project, suggestion.clone(), || {
            db.db()?.execute_batch("DROP TRIGGER interrupted")?;
            anyhow::bail!("withdrawn while saving")
        });
        let error = stopped
            .err()
            .context("cannot retry without authorization")?;
        assert!(!error.is::<RejectedOpportunity>());
        assert_eq!(error.to_string(), "withdrawn while saving");
        assert_eq!(db.record_ids(&project)?, before);
        assert_eq!(db.local::<Id>(&key)?, None);
        db.db()?.execute_batch(interrupt)?;
        db.append_opportunity(&project, suggestion.clone(), || {
            db.db()?.execute_batch("DROP TRIGGER interrupted")?;
            Ok(())
        })?;
        let duplicate = db
            .append_opportunity(&project, suggestion, || {
                panic!("project refusals cannot retry")
            })
            .err()
            .context("duplicate must be rejected")?;
        assert!(duplicate.is::<RejectedOpportunity>());
        drop(db);
        let db = Store::open(&path, me)?;
        assert_eq!(db.record_ids(&project)?.len(), before.len() + 1);
        assert_eq!(db.local::<Id>(&key)?.as_ref(), Some(&basis));
        assert!(db.view(&project)?.maintenance.contains_key(&basis));
        assert_eq!(db.search(&project, "concourse", 512)?.len(), 1);
        let records = db.records(&project, &db.record_ids(&project)?)?;
        peer.ingest(&project, &records)?;
        assert_eq!(peer.ingest(&project, &records)?, 0);
        assert!(peer.view(&project)?.maintenance.contains_key(&basis));
        assert_eq!(peer.local::<Id>(&key)?, None);
        Ok(())
    }

    #[test]
    fn interrupted_rejection_keeps_the_prior_complete_outcome() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("owner"), Identity::generate())?;
        let marker = discovery_key("project");
        let outcome = "maintenance-attempt/v1/project";
        db.set_local_batch(&[
            (&marker, serde_json::json!("previous")),
            (outcome, serde_json::json!("no_gap")),
        ])?;
        db.db()?.execute_batch(
            "CREATE TEMP TRIGGER fail_outcome BEFORE INSERT ON local
            WHEN NEW.id LIKE 'maintenance-attempt/%'
            BEGIN SELECT RAISE(ABORT,'interrupted outcome'); END;",
        )?;
        assert!(
            db.set_local_batch(&[
                (&marker, serde_json::json!("current")),
                (outcome, serde_json::json!("unknown_reference"))
            ])
            .is_err()
        );
        assert_eq!(db.local::<Id>(&marker)?.as_deref(), Some("previous"));
        assert_eq!(db.local::<Id>(outcome)?.as_deref(), Some("no_gap"));
        Ok(())
    }
}
