use super::*;
use kithrail_sync::Address;
use std::collections::{BTreeMap, VecDeque};
use tokio::task::JoinSet;

/// Both kinds of change can help a neighbor. A remote record was
/// already pulled, so only a local write needs a reverse notification.
#[derive(Clone)]
pub(super) enum Change {
    Local(Id),
    Relayed(Id),
}

impl Change {
    fn project(self) -> Id {
        match self {
            Self::Local(p) | Self::Relayed(p) => p,
        }
    }
}

/// A manual pull can overlap the regular schedule. Keep the indicator
/// until both finish, even when a pull is cancelled during shutdown.
struct PullGuard<'a> {
    state: &'a Mutex<Inner>,
    key: String,
}

impl<'a> PullGuard<'a> {
    fn start(state: &'a Mutex<Inner>, a: &Address) -> Self {
        let key = format!("{}/{}", a.project, a.addr.id);
        let mut inner = state.lock();
        let link = inner.links.entry(key.clone()).or_insert_with(|| Link {
            endpoint: a.addr.id.to_string(),
            project: a.project.clone(),
            ..Default::default()
        });
        link.pulling_since.get_or_insert_with(now);
        link.active_pulls += 1;
        Self { state, key }
    }
}

impl Drop for PullGuard<'_> {
    fn drop(&mut self) {
        let mut inner = self.state.lock();
        if let Some(link) = inner.links.get_mut(&self.key) {
            link.active_pulls = link.active_pulls.saturating_sub(1);
            if link.active_pulls == 0 {
                link.pulling_since = None;
            }
        }
    }
}

impl Runtime {
    pub async fn sync_one(&self, a: &Address) -> Result<usize> {
        let peer = self.peer.as_ref().context("networking disabled")?;
        let guard = PullGuard::start(&self.state, a);
        let start = std::time::Instant::now();
        let progress = peer
            .pull_controlled(a, || {
                u64::from(self.state.lock().settings.max_sync_mib) * 1048576
            })
            .await;
        let mut inner = self.state.lock();
        let link = inner
            .links
            .get_mut(&guard.key)
            .context("sync link removed")?;
        link.last_pull_ms = Some(start.elapsed().as_millis() as u64);
        let first = !link.online;
        match progress {
            Ok(stats) => {
                let changed = link.offers.update(start, stats.activity);
                if changed {
                    self.wake.notify_one();
                }
                link.online = true;
                link.last_sync = now();
                link.error = None;
                link.received = link.received.saturating_add(stats.bytes);
                link.reconnects = link.reconnects.saturating_add(u64::from(stats.reconnected));
                link.deferred = stats.deferred;
                link.deferred_bytes = stats.deferred_bytes;
                link.largest_deferred = stats.largest_deferred;
                drop(inner);
                if first || stats.changed {
                    self.bump("");
                    if stats.changed {
                        let _ = self.signals.send(Change::Relayed(a.project.clone()));
                    }
                    self.interrupt_obsolete(&a.project);
                }
                Ok(stats.events + stats.objects)
            }
            Err(e) => {
                link.online = false;
                link.error = Some(e.to_string());
                drop(inner);
                self.interrupt_obsolete(&a.project);
                Err(e)
            }
        }
    }

    pub(crate) async fn synchronize(self: Arc<Self>) {
        let Some(peer) = self.peer.as_deref() else {
            return;
        };
        // Joining a gossip topic can fail or wait on a full sender queue.
        // Neither the first pull after a restart nor any subsequent inventory
        // exchange depends on the gossip service accepting a request.
        tokio::select! {
            _ = self.stop.cancelled() => {},
            _ = self.gossip(peer) => {},
            _ = self.reconcile(peer, Duration::from_secs(15)) => {},
        }
    }

    async fn gossip(&self, peer: &Peer) {
        let mut signals = self.signals.subscribe();
        let mut periodic = tokio::time::interval(Duration::from_secs(15));
        periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let announce = tokio::select! {
                s = signals.recv() => s.ok().map(Change::project),
                _ = periodic.tick() => None,
            };
            let projects = match &announce {
                Some(p) => vec![p.clone()],
                None => self.db.projects().unwrap_or_default(),
            };
            for p in projects {
                let hint = async {
                    peer.subscribe(&p).await?;
                    if announce.is_some() {
                        peer.announce(&p, &self.revision().to_string()).await?;
                    }
                    Ok::<_, anyhow::Error>(())
                };
                // Bound time spent on a single topic. A later tick retries
                // subscription and only signed records affect local state.
                let _ = tokio::time::timeout(Duration::from_secs(2), hint).await;
            }
        }
    }

    async fn reconcile(self: &Arc<Self>, peer: &Peer, interval: Duration) {
        let mut signals = self.signals.subscribe();
        let mut pulls = JoinSet::new();
        let mut queue = PullQueue::default();
        let mut periodic = tokio::time::interval(interval);
        periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            // Keep queued peers in order when the first few are busy or
            // disconnected. A completed pull immediately frees a slot.
            while pulls.len() < 8 {
                let Some((key, address)) = queue.next() else {
                    break;
                };
                let rt = self.clone();
                let task = pulls.spawn(async move {
                    let _ = rt.sync_one(&address).await;
                });
                queue.running.insert(task.id(), key);
            }
            let projects = tokio::select! {
                changed = peer.notified_contacts() => {
                    for address in changed {
                        queue.schedule(address);
                    }
                    tokio::time::sleep(Duration::from_millis(90)).await;
                    continue
                }
                s = signals.recv() => match s {
                    Ok(Change::Local(p)) => Some(vec![p]),
                    Ok(Change::Relayed(_)) => continue,
                    Err(_) => None,
                },
                _ = periodic.tick() => None,
                Some(done) = pulls.join_next_with_id(), if !pulls.is_empty() => {
                    // A failed task must also release its peer's slot.
                    let id = match done {
                        Ok((id, ())) => id,
                        Err(err) => err.id(),
                    };
                    queue.finished(id);
                    continue
                }
            };
            // Periodic reconciliation still visits every project, even
            // when a neighbor disappears without sending a hint.
            for p in projects.unwrap_or_else(|| self.db.projects().unwrap_or_default()) {
                for a in peer.contacts(&p).unwrap_or_default() {
                    queue.schedule(a);
                }
            }
        }
    }
}

// Different projects can share a device. Limit background pulls per
// destination to leave capacity for other members and manual pairing.
type PullKey = (String, String); // endpoint, project
const PER_DEVICE: usize = 2;

/// The newest contact wins, even if the old address is already queued.
/// A signal or periodic tick during an in-flight pull schedules exactly one
/// follow-up behind the other peers. Otherwise a missed tick costs 15 seconds.
#[derive(Default)]
struct PullQueue {
    ready: VecDeque<PullKey>,
    pending: BTreeMap<PullKey, Address>,
    running: BTreeMap<tokio::task::Id, PullKey>,
}

impl PullQueue {
    fn schedule(&mut self, a: Address) {
        let key = (a.addr.id.to_string(), a.project.clone());
        if self.pending.insert(key.clone(), a).is_none()
            && !self.running.values().any(|k| *k == key)
        {
            self.ready.push_back(key);
        }
    }

    fn next(&mut self) -> Option<(PullKey, Address)> {
        let index = self
            .ready
            .iter()
            .position(|k| self.running.values().filter(|run| run.0 == k.0).count() < PER_DEVICE)?;
        let key = self.ready.remove(index)?;
        let address = self.pending.remove(&key)?;
        Some((key, address))
    }

    fn finished(&mut self, id: tokio::task::Id) {
        if let Some(key) = self.running.remove(&id)
            && self.pending.contains_key(&key)
        {
            self.ready.push_back(key);
        }
    }
}

#[cfg(test)]
mod tests;
