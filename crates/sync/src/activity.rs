//! Transient coordination on authenticated project pulls. No request text,
//! secrets, account details or limits are shared. Hints are never ingested
//! into the event log and grant no permission to act or approve anything.
use super::*;
use std::sync::Mutex as Lock;

const MAX: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityHint {
    pub step: Id,
    pub agent: Option<Id>,
    pub started: bool,
}

impl ActivityHint {
    fn valid(&self) -> bool {
        valid_hash(&self.step) && self.agent.as_deref().is_none_or(valid_hash)
    }
    pub(super) fn filtered(items: Vec<Self>) -> Vec<Self> {
        items.into_iter().take(MAX).filter(Self::valid).collect()
    }
}

#[derive(Clone, Default)]
pub(super) struct Activity(Arc<Lock<Map<Map<ActivityHint>>>>);

impl Activity {
    pub fn snapshot(&self, project: &str) -> Vec<ActivityHint> {
        self.0
            .lock()
            .ok()
            .and_then(|local| {
                local
                    .get(project)
                    .map(|hints| hints.values().cloned().collect())
            })
            .unwrap_or_default()
    }

    fn offer(&self, project: &str, hint: ActivityHint) -> Option<WorkNotice> {
        if !hint.valid() {
            return None;
        }
        let mut local = self.0.lock().ok()?;
        let project = project.to_owned();
        let active = local.entry(project.clone()).or_default();
        if active.len() >= MAX {
            return None;
        }
        let key = kithrail_core::id();
        active.insert(key.clone(), hint);
        Some(WorkNotice {
            activity: self.clone(),
            project,
            key,
        })
    }
}

pub struct WorkNotice {
    activity: Activity,
    project: Id,
    key: Id,
}

impl WorkNotice {
    pub fn start(&self) {
        if let Ok(mut local) = self.activity.0.lock()
            && let Some(item) = local
                .get_mut(&self.project)
                .and_then(|active| active.get_mut(&self.key))
        {
            item.started = true;
        }
    }
}

impl Drop for WorkNotice {
    fn drop(&mut self) {
        if let Ok(mut local) = self.activity.0.lock()
            && let Some(active) = local.get_mut(&self.project)
        {
            active.remove(&self.key);
            if active.is_empty() {
                local.remove(&self.project);
            }
        }
    }
}

impl Peer {
    pub fn local_work(&self, project: &str) -> Vec<ActivityHint> {
        self.server.activity.snapshot(project)
    }
    pub fn offer_work(&self, project: &str, hint: ActivityHint) -> Option<WorkNotice> {
        self.server.activity.offer(project, hint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_are_bounded_private_and_removed_on_drop() {
        let local = Activity::default();
        let mut hint = ActivityHint {
            step: "a".repeat(64),
            agent: None,
            started: false,
        };
        let first = local.offer("one", hint.clone()).unwrap();
        assert!(local.snapshot("two").is_empty());
        assert!(!local.snapshot("one")[0].started);
        first.start();
        assert!(local.snapshot("one")[0].started);
        let held = (1..MAX)
            .map(|_| local.offer("one", hint.clone()).unwrap())
            .collect::<Vec<_>>();
        assert!(local.offer("one", hint.clone()).is_none());
        drop(held);
        hint.step.clear();
        assert!(local.offer("one", hint).is_none());
        drop(first);
        assert!(local.snapshot("one").is_empty());
    }
}
