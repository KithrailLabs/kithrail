//! A single authenticated request and bounded signed receipt on a separate
//! protocol. No gossip, project event or serialized executable enters this
//! path. Every receiver must also enforce a local, revocable device grant.
use super::*;
use kithrail_core::{digest, id};
use kithrail_identity::Signed;
use std::sync::{OnceLock, Weak};

pub(super) const PROTOCOL: &[u8] = b"kithrail/device-supervision/1";
const REQUEST: &str = "kithrail/device-supervision/request/v1";
const RECEIPT: &str = "kithrail/device-supervision/receipt/v1";
const LIMIT: usize = 4096;
const WAIT: Duration = Duration::from_secs(12);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Intent {
    Inspect {},
    PreviewStop {},
    Stop { approval: Id },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u16,
    project: Id,
    policy: Id,
    controller: Id,
    target: Id,
    nonce: Id,
    issued_at: u64,
    intent: Intent,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Capacity {
    Disabled,
    Draining,
    Paused,
    Unassigned,
    Waiting,
    Busy,
    Available,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub capacity: Capacity,
    pub project_jobs: u16,
    pub expires_at: u64,
    pub can_stop: bool,
    pub approval: Option<Id>,
    pub approve_before: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub version: u16,
    pub project: Id,
    pub controller: Id,
    pub target: Id,
    pub request: Id,
    pub issued_at: u64,
    pub status: Status,
}

pub trait Handler: Send + Sync {
    fn receive_supervision(
        &self,
        project: &str,
        policy: &str,
        controller: &str,
        nonce: &str,
        intent: Intent,
    ) -> Result<Status>;
}

/// Remote control implies shared control. In addition to explicit device
/// consent, require a current owner-signed affiliation on this project.
pub fn deadline(charter: &Charter, target: &str, controller: &str, at: u64) -> Result<u64> {
    let p = charter.current();
    let group = p
        .evaluator(target, at)
        .context("target is not a trusted active member")?;
    ensure!(
        target != controller
            && p.public_reviews.is_some()
            && p.evaluator(controller, at) == Some(group),
        "assign both trusted devices to one verified operator group first"
    );
    Ok([p.grant(target, at)?, p.grant(controller, at)?]
        .into_iter()
        .map(|g| g.expires)
        .filter(|t| *t != 0)
        .min()
        .unwrap_or(u64::MAX))
}

impl Request {
    fn verify(&self, db: &Store, caller: &str, at: u64) -> Result<()> {
        ensure!(
            self.version == 1
                && self.target == db.identity().id()
                && valid_hash(&self.nonce)
                && self.issued_at.abs_diff(at) <= 30
                && self.project.len() <= 64
                && valid_hash(&self.controller)
                && !matches!(&self.intent,Intent::Stop{approval} if !valid_hash(approval)),
            "invalid or stale supervision request"
        );
        let ch = db.charter(&self.project)?;
        ensure!(
            self.policy == ch.head()
                && ch.current().grant(&self.controller, at)?.device.endpoint == caller,
            "different controller endpoint or project revision"
        );
        deadline(&ch, &self.target, &self.controller, at)?;
        Ok(())
    }
}

type Target = Arc<OnceLock<Weak<dyn Handler>>>;

#[derive(Clone)]
pub(super) struct Service {
    db: Store,
    target: Target,
    slots: Arc<Semaphore>,
}
impl fmt::Debug for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Kithrail device supervision")
    }
}

fn encode_frame<T: Serialize>(db: &Store, packet: &T) -> Result<Vec<u8>> {
    let data = serde_json::to_vec(packet)?;
    ensure!(
        data.len() <= LIMIT && db.reserve_peer_payload(data.len() as u64)?,
        "management message exceeds the device transfer allowance"
    );
    Ok(data)
}

fn decode_frame<T: serde::de::DeserializeOwned + Serialize>(db: &Store, bytes: &[u8]) -> Result<T> {
    ensure!(
        bytes.len() <= LIMIT && db.reserve_peer_payload(bytes.len() as u64)?,
        "invalid management message or allowance"
    );
    let message: T = serde_json::from_slice(bytes)?;
    ensure!(
        serde_json::to_vec(&message)? == bytes,
        "noncanonical supervision frame"
    );
    Ok(message)
}

impl Service {
    pub(super) fn new(db: Store) -> Self {
        Self {
            db,
            target: Arc::default(),
            slots: Arc::new(Semaphore::new(4)),
        }
    }
    async fn serve(&self, connection: &Connection) -> Result<()> {
        let handler = self
            .target
            .get()
            .and_then(Weak::upgrade)
            .context("disabled")?;
        let (mut tx, mut rx) = connection.accept_bi().await?;
        let bytes = rx.read_to_end(LIMIT).await?;
        let request: Signed<Request> = decode_frame(&self.db, &bytes)?;
        let q = &request.value;
        q.verify(&self.db, &connection.remote_id().to_string(), now())?;
        request.verify(REQUEST, &q.controller)?;
        let status = handler.receive_supervision(
            &q.project,
            &q.policy,
            &q.controller,
            &q.nonce,
            q.intent.clone(),
        )?;
        q.verify(&self.db, &connection.remote_id().to_string(), now())?;
        let receipt = self.db.identity().sign(
            RECEIPT,
            Receipt {
                version: 1,
                project: q.project.clone(),
                controller: q.controller.clone(),
                target: q.target.clone(),
                request: request.hash(),
                issued_at: now(),
                status,
            },
        );
        tx.write_all(&encode_frame(&self.db, &receipt)?).await?;
        tx.finish()?;
        let _ = tx.stopped().await;
        Ok(())
    }
}

impl ProtocolHandler for Service {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        let Ok(_permit) = self.slots.clone().try_acquire_owned() else {
            connection.close(1u32.into(), b"unavailable");
            return Ok(());
        };
        // No error strings, keys or membership hints leave the target.
        if !matches!(timeout(WAIT, self.serve(&connection)).await, Ok(Ok(()))) {
            connection.close(1u32.into(), b"unavailable");
        }
        Ok(())
    }
}

impl Peer {
    pub fn attach_supervision(&self, handler: Weak<dyn Handler>) -> Result<()> {
        self.supervision
            .target
            .set(handler)
            .map_err(|_| anyhow::anyhow!("supervision already attached"))
    }

    pub async fn supervise(
        &self,
        project: &str,
        target: &str,
        intent: Intent,
    ) -> Result<Signed<Receipt>> {
        timeout(WAIT, self.request_supervision(project, target, intent))
            .await
            .context("supervision timed out. Check the device before retrying")?
    }

    async fn request_supervision(
        &self,
        project: &str,
        target: &str,
        intent: Intent,
    ) -> Result<Signed<Receipt>> {
        let db = &self.server.db;
        let actor = db.identity().id();
        let charter = db.charter(project)?;
        let at = now();
        deadline(&charter, target, &actor, at)?;
        let endpoint = &charter.current().grant(target, at)?.device.endpoint;
        let contact = self
            .contacts(project)?
            .into_iter()
            .find(|a| a.addr.id.to_string() == *endpoint)
            .context("pair or refresh this project peer first")?;
        let connection = self
            .router
            .endpoint()
            .connect(contact.addr, PROTOCOL)
            .await
            .context("the selected peer is offline or does not support supervision")?;
        let current = db.charter(project)?;
        ensure!(
            current.head() == charter.head() && connection.remote_id().to_string() == *endpoint,
            "peer or policy changed"
        );
        deadline(&current, target, &actor, now())?;
        let request = db.identity().sign(
            REQUEST,
            Request {
                version: 1,
                project: project.to_owned(),
                policy: current.head(),
                controller: actor.clone(),
                target: target.to_owned(),
                nonce: digest(&id()),
                issued_at: now(),
                intent,
            },
        );
        let (mut tx, mut rx) = connection.open_bi().await?;
        tx.write_all(&encode_frame(db, &request)?).await?;
        tx.finish()?;
        let bytes = rx
            .read_to_end(LIMIT)
            .await
            .context("supervision denied or interrupted. Check the device before retrying")?;
        let reply: Signed<Receipt> = decode_frame(db, &bytes)?;
        reply.verify(RECEIPT, target)?;
        let r = &reply.value;
        let at = now();
        let limit = deadline(&current, target, &actor, at)?;
        ensure!(
            r.version == 1
                && r.project == project
                && r.target == target
                && r.controller == actor
                && r.issued_at.abs_diff(at) <= 30
                && r.request == request.hash()
                && db.charter(project)?.head() == current.head()
                && at.max(r.issued_at) < r.status.expires_at
                && r.status.expires_at <= limit
                && r.status.expires_at <= r.issued_at.saturating_add(7 * 86_400),
            "wrong or outdated supervision receipt"
        );
        match request.value.intent {
            Intent::PreviewStop {} => ensure!(
                r.status.can_stop
                    && r.status.approval.as_deref().is_some_and(valid_hash)
                    && r.status
                        .approve_before
                        .is_some_and(|end| at.max(r.issued_at) < end
                            && end <= r.issued_at.saturating_add(60)
                            && end <= r.status.expires_at),
                "expired or unavailable stop confirmation"
            ),
            Intent::Inspect {} | Intent::Stop { .. } => {
                ensure!(
                    r.status.approval.is_none() && r.status.approve_before.is_none(),
                    "unexpected stop authorization"
                );
                if matches!(request.value.intent, Intent::Stop { .. }) {
                    ensure!(
                        r.status.can_stop
                            && matches!(r.status.capacity, Capacity::Disabled | Capacity::Draining),
                        "check the device again before relying on this stop"
                    );
                }
            }
        }
        Ok(reply)
    }
}
