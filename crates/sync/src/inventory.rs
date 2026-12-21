//! Only changed pages of the event and object inventories cross the wire.
//! Page equality is an optimization. Records and packets still require
//! independent signature, scope and content verification before ingestion.
use super::*;
use kithrail_core::digest;
const PAGE: usize = 256;
const MAX_PAGES: usize = 65536;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Summary {
    events: Vec<Id>,
    objects: Vec<Id>,
}
#[derive(Debug)]
pub(super) struct Inventory {
    pub project: Id,
    pub policy: Id,
    pub control: Id,
    events: Vec<Id>,
    objects: Vec<(Id, u64)>,
}
fn hashes<T: Serialize>(values: &[T]) -> Vec<Id> {
    values.chunks(PAGE).map(digest).collect()
}
fn page<T>(values: &[T], offset: usize) -> Result<&[T]> {
    let start = offset.checked_mul(PAGE).context("page overflow")?;
    ensure!(start < values.len(), "unknown inventory page");
    Ok(&values[start..(start + PAGE).min(values.len())])
}
impl Inventory {
    pub fn new(db: &Store, project: &str, policy: Id) -> Result<Self> {
        let (view, objects) = db.inventory_view(project)?;
        Ok(Self {
            project: project.into(),
            policy,
            control: confirmation::control(&view),
            events: db.record_ids(project)?,
            objects,
        })
    }
    pub(super) fn available_ids(&self) -> impl Iterator<Item = &Id> {
        self.objects.iter().map(|(key, _)| key)
    }
    pub fn summary(&self) -> Summary {
        Summary {
            events: hashes(&self.events),
            objects: hashes(&self.objects),
        }
    }
    pub fn object_len(&self, id: &str) -> Option<u64> {
        self.objects
            .binary_search_by(|(name, _)| name.as_str().cmp(id))
            .ok()
            .map(|i| self.objects[i].1)
    }
    pub fn answer(&self, index: usize, objects: bool) -> Result<Answer> {
        if objects {
            Ok(Answer::ObjectPage(page(&self.objects, index)?.to_vec()))
        } else {
            Ok(Answer::EventPage(page(&self.events, index)?.to_vec()))
        }
    }

    pub async fn receive(
        &self,
        db: &Store,
        session: &exchange::Exchange,
        remote: Summary,
        progress: &mut Progress,
    ) -> Result<(Vec<(Id, u64)>, bool)> {
        let local = self.summary();
        ensure!(
            remote.events.len() <= MAX_PAGES && remote.objects.len() <= MAX_PAGES,
            "unreasonable inventory size"
        );
        let p = &self.project;
        let mut known: BTreeSet<_> = self.events.iter().cloned().collect();
        let mut shared = 0;
        for (index, hash) in remote.events.iter().enumerate() {
            if local.events.get(index) == Some(hash) {
                shared += page(&self.events, index)?.len();
                continue;
            }
            let Answer::EventPage(ids) = session
                .request(Query::Page {
                    index,
                    objects: false,
                })
                .await?
            else {
                bail!("event inventory unavailable")
            };
            ensure!(
                !ids.is_empty()
                    && ids.len() <= PAGE
                    && ids.iter().all(|k| valid_hash(k))
                    && digest(&ids) == *hash,
                "invalid event inventory"
            );
            progress.event_pages += 1;
            let page_len = ids.len();
            let missing: Vec<_> = ids
                .into_iter()
                .filter(|k| known.insert(k.clone()))
                .collect();
            shared += page_len - missing.len();
            let mut batch = Vec::new();
            let mut bytes = 0usize;
            for page in missing.chunks(16) {
                let Answer::Records(records) = session
                    .request(Query::Records { ids: page.to_vec() })
                    .await?
                else {
                    bail!("records denied")
                };
                ensure!(
                    records.len() == page.len()
                        && records.iter().zip(page).all(|(r, k)| r.hash() == *k),
                    "record mismatch"
                );
                bytes += serde_json::to_vec(&records)?.len();
                batch.extend(records);
                // Keep memory bounded while amortizing causal replay and SQLCipher commits.
                if bytes >= PACKET_LIMIT {
                    progress.events += db.ingest(p, &batch)?;
                    batch.clear();
                    bytes = 0;
                }
            }
            if !batch.is_empty() {
                progress.events += db.ingest(p, &batch)?;
            }
        }
        let mut present: BTreeSet<_> = db.object_ids(p)?.into_iter().collect();
        let desired = db.references(p)?;
        let mut needed = vec![];
        for (index, hash) in remote.objects.iter().enumerate() {
            if local.objects.get(index) == Some(hash) {
                continue;
            }
            let Answer::ObjectPage(entries) = session
                .request(Query::Page {
                    index,
                    objects: true,
                })
                .await?
            else {
                bail!("object inventory unavailable")
            };
            ensure!(
                !entries.is_empty() && entries.len() <= PAGE && digest(&entries) == *hash,
                "invalid object inventory"
            );
            progress.object_pages += 1;
            for (id, bytes) in entries {
                ensure!(
                    valid_hash(&id) && (48..=128 * 1024 * 1024 + 48).contains(&bytes),
                    "invalid object descriptor"
                );
                if desired.contains(&id) && present.insert(id.clone()) {
                    needed.push((id, bytes));
                }
            }
        }
        // Make small reports available even while a large snapshot is pending.
        needed.sort_unstable_by_key(|(_, bytes)| *bytes);
        // A peer with a distinct history can be missing records even
        // when our pre-pull inventory had the very same length.
        Ok((needed, shared < self.events.len()))
    }
}
