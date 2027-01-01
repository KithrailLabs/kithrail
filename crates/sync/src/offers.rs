//! A private recipient fetch runs before the recipient has local project
//! membership. It never grants access to the event log or device controls.
use super::*;
use kithrail_identity::{Signed, check_operator_key};
use std::sync::{OnceLock, Weak};

pub(super) const PROTOCOL: &[u8] = b"kithrail/public-offer/1";
const SOURCE: &str = "kithrail/public-source/v1";
const FETCH: &str = "kithrail/public-fetch/v1";
const MAX_REQUEST: usize = 8192;
pub const MAX_DELIVERY: usize = 256 * 1024;
const WAIT: Duration = Duration::from_secs(8);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    version: u16,
    pub publisher: Id,
    device: Id,
    address: EndpointAddr,
    issued_at: u64,
    expires_at: u64,
}

impl Source {
    pub fn matches(&self, contact: &Address) -> bool {
        self.address.id == contact.addr.id
    }
}

pub type Pin = Signed<Source>;

fn check(pin: &Pin, at: u64) -> Result<()> {
    let src = &pin.value;
    ensure!(
        src.version == 1
            && src.publisher != src.device
            && src.issued_at <= at
            && at < src.expires_at
            && src.expires_at - src.issued_at <= 720 * 3600
            && !src.address.addrs.is_empty()
            && serde_json::to_vec(pin)?.len() <= 4096,
        "invalid or expired offer source"
    );
    check_operator_key(&src.device)?;
    pin.verify(SOURCE, &src.publisher)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fetch {
    pin: Pin,
    endpoint: Id,
    issued_at: u64,
    after: Option<Id>,
    known: BTreeSet<Id>,
}

impl Fetch {
    fn bounded(&self) -> bool {
        self.known.len() <= 32
            && self.known.iter().all(|s| valid_hash(s))
            && self.after.as_deref().is_none_or(valid_hash)
    }
}

/// Only the publisher runtime knows how to authorize and construct the
/// recipient envelope. Both signing identity and transport must match.
pub trait Handler: Send + Sync {
    fn public_offer(
        &self,
        device: &str,
        endpoint: &str,
        after: Option<&str>,
        known: &BTreeSet<Id>,
    ) -> Result<Option<Vec<u8>>>;
}

#[derive(Clone)]
pub(super) struct Service {
    db: Store,
    target: Arc<OnceLock<Weak<dyn Handler>>>,
    slots: Arc<Semaphore>,
}

impl fmt::Debug for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Kithrail private offer pickup")
    }
}

impl Service {
    pub(super) fn new(db: Store) -> Self {
        Self {
            db,
            target: Arc::default(),
            slots: Arc::new(Semaphore::new(2)),
        }
    }

    fn verify_request(&self, bytes: &[u8], remote: &str, at: u64) -> Result<Fetch> {
        ensure!(bytes.len() <= MAX_REQUEST);
        let request: Signed<Fetch> = serde_json::from_slice(bytes)?;
        let q = &request.value;
        let src = &q.pin.value;
        let me = self.db.identity().device();
        ensure!(
            src.publisher == me.id
                && src.address.id.to_string() == me.endpoint
                && q.endpoint == remote
                && q.issued_at.abs_diff(at) <= 30
                && q.bounded()
                && serde_json::to_vec(&request)? == bytes
        );
        check(&q.pin, at)?;
        request.verify(FETCH, &src.device)?;
        Ok(request.value)
    }

    async fn serve(&self, connection: &Connection) -> Result<()> {
        let handler = self
            .target
            .get()
            .and_then(Weak::upgrade)
            .context("disabled")?;
        let (mut tx, mut rx) = connection.accept_bi().await?;
        let bytes = rx.read_to_end(MAX_REQUEST).await?;
        let q = self.verify_request(&bytes, &connection.remote_id().to_string(), now())?;
        ensure!(self.db.reserve_peer_payload(bytes.len() as u64)?);
        let until = q.pin.value.expires_at;
        let payload = tokio::task::spawn_blocking(move || {
            handler.public_offer(
                &q.pin.value.device,
                &q.endpoint,
                q.after.as_deref(),
                &q.known,
            )
        })
        .await??
        .unwrap_or_default();
        ensure!(
            now() < until
                && payload.len() <= MAX_DELIVERY
                && self.db.reserve_peer_payload(payload.len() as u64)?
        );
        if !payload.is_empty() {
            tx.write_all(&payload).await?;
        }
        tx.finish()?;
        let _ = tx.stopped().await;
        Ok(())
    }
}

impl ProtocolHandler for Service {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        let Ok(_slot) = self.slots.clone().try_acquire_owned() else {
            connection.close(1u32.into(), b"unavailable");
            return Ok(());
        };
        if !matches!(timeout(WAIT, self.serve(&connection)).await, Ok(Ok(()))) {
            connection.close(1u32.into(), b"unavailable");
        }
        Ok(())
    }
}

impl Peer {
    pub fn attach_offers(&self, handler: Weak<dyn Handler>) -> Result<()> {
        self.offers
            .target
            .set(handler)
            .map_err(|_| anyhow::anyhow!("offer service already attached"))
    }

    pub fn offer_source(&self, device: Id, hours: u16) -> Result<Pin> {
        ensure!((1..=720).contains(&hours), "choose 1 to 720 hours");
        let who = self.server.db.identity();
        let at = now();
        let address = self.addr();
        self.server.validate_address(&address)?;
        let pin = who.sign(
            SOURCE,
            Source {
                version: 1,
                publisher: who.id(),
                device,
                address,
                issued_at: at,
                expires_at: at + u64::from(hours) * 3600,
            },
        );
        check(&pin, at)?;
        Ok(pin)
    }

    pub fn check_offer_source(&self, pin: &Pin) -> Result<()> {
        let me = self.server.db.identity().device();
        ensure!(
            pin.value.device == me.id && pin.value.address.id.to_string() != me.endpoint,
            "offer source is for a different device"
        );
        check(pin, now())?;
        self.server.validate_address(&pin.value.address)
    }

    /// The caller must independently verify the signed listing, invitation
    /// and publisher contact before using the returned private envelope.
    pub async fn fetch_offer(
        &self,
        pin: &Pin,
        after: Option<Id>,
        known: BTreeSet<Id>,
    ) -> Result<Option<Vec<u8>>> {
        timeout(WAIT, async {
            self.check_offer_source(pin)?;
            let db = &self.server.db;
            let conn = self
                .router
                .endpoint()
                .connect(pin.value.address.clone(), PROTOCOL)
                .await?;
            ensure!(conn.remote_id() == pin.value.address.id);
            self.check_offer_source(pin)?;
            let request = Fetch {
                pin: pin.clone(),
                endpoint: db.identity().device().endpoint,
                issued_at: now(),
                after,
                known,
            };
            ensure!(request.bounded());
            let bytes = serde_json::to_vec(&db.identity().sign(FETCH, request))?;
            ensure!(bytes.len() <= MAX_REQUEST && db.reserve_peer_payload(bytes.len() as u64)?);
            let (mut tx, mut rx) = conn.open_bi().await?;
            tx.write_all(&bytes).await?;
            tx.finish()?;
            let mut payload = Vec::new();
            while let Some(chunk) = rx.read_chunk(MAX_DELIVERY + 1 - payload.len()).await? {
                ensure!(
                    chunk.len() <= MAX_DELIVERY - payload.len()
                        && db.reserve_peer_payload(chunk.len() as u64)?
                );
                payload.extend_from_slice(&chunk);
            }
            self.check_offer_source(pin)?;
            Ok((!payload.is_empty()).then_some(payload))
        })
        .await
        .context("public offer fetch timed out")?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[tokio::test]
    async fn only_the_pinned_recipient_can_sign_a_fresh_fetch_on_its_own_endpoint() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let issuer = Peer::loopback(
            Store::open(dir.path().join("issuer"), Identity::generate())?,
            0,
        )
        .await?;
        let target = Identity::generate();
        let other = Identity::generate();
        let pin = issuer.offer_source(target.id(), 1)?;
        let endpoint = target.device().endpoint;
        let at = now();
        let fetch = Fetch {
            pin,
            endpoint: endpoint.clone(),
            issued_at: at,
            after: None,
            known: BTreeSet::new(),
        };
        let missing = serde_json::to_vec(&fetch)?;
        let signed = target.sign(FETCH, fetch);
        let bytes = serde_json::to_vec(&signed)?;
        let service = &issuer.offers;
        service.verify_request(&bytes, &endpoint, at)?;
        assert!(service.verify_request(&missing, &endpoint, at).is_err());
        assert!(
            service
                .verify_request(&bytes, &other.device().endpoint, at)
                .is_err()
        );
        assert!(service.verify_request(&bytes, &endpoint, at + 31).is_err());
        let wrong = serde_json::to_vec(&other.sign(FETCH, signed.value))?;
        assert!(service.verify_request(&wrong, &endpoint, at).is_err());
        issuer.close().await?;
        Ok(())
    }
}
