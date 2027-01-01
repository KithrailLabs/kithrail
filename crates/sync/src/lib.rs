//! Direct, authenticated anti-entropy with private gossip hints. A gossip
//! message is never trusted as an event, command, contact or claim.
use anyhow::{Context, Result, bail, ensure};
use futures_lite::StreamExt;
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMode, RelayUrl, SecretKey,
    address_lookup::memory::MemoryLookup,
    endpoint::{BindOpts, Connection, presets},
    protocol::{AcceptError, ProtocolHandler, Router},
};
use iroh_blobs::{
    Hash,
    get::fsm,
    protocol::{GetRequest, Request as BlobRequest},
    provider::{self, StreamPair, events::EventSender},
    store::mem::MemStore,
};
use iroh_gossip::{Event as Hint, Gossip, GossipSender, TopicId};
use kithrail_core::{Id, Map, now, valid_hash};
use kithrail_identity::{Charter, Record, decode, encode};
use kithrail_store::Store;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{Mutex, Notify, Semaphore},
    time::timeout,
};

mod activity;
mod confirmation;
pub use activity::{ActivityHint, WorkNotice};
pub use confirmation::{Confirmation, Integrity, confirmations, last_integrity, verify_holdings};
mod discovery;
mod exchange;
mod inventory;
pub mod offers;
pub mod supervision;
use discovery::Card;
use inventory::{Inventory, Summary};
const ALPN: &[u8] = b"kithrail/event-log/2";
const PACKET_LIMIT: usize = 16 * 1024 * 1024;
const SESSION_LIMIT: Duration = Duration::from_secs(60);

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    project: Id,
    query: Query,
}
#[derive(Debug, Serialize, Deserialize)]
enum Query {
    Index {
        head: Id,
        contact: Box<Card>,
        known: Map<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        challenge: Option<Id>,
    },
    Wake,
    Page {
        index: usize,
        objects: bool,
    },
    Records {
        ids: Vec<Id>,
    },
    Blob {
        id: Id,
        remaining: u64,
    },
}
#[derive(Debug, Serialize, Deserialize)]
enum Answer {
    Index {
        policy: Option<Charter>,
        summary: Summary,
        contacts: Vec<Card>,
        #[serde(default)]
        supports_wake: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        activity: Vec<ActivityHint>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirmation: Option<Box<confirmation::Statement>>,
    },
    Acknowledged,
    EventPage(Vec<Id>),
    ObjectPage(Vec<(Id, u64)>),
    Records(Vec<Record>),
    Blob {
        hash: Hash,
        bytes: u64,
    },
    Deferred,
    Denied,
    /// Both grants are still valid, but the inventory was built under an older policy.
    Refresh,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Progress {
    /// Recovered a stalled or superseded control exchange before any artifact transfer.
    #[serde(default)]
    pub reconnected: bool,
    #[serde(skip)]
    pub activity: Vec<ActivityHint>,
    pub events: usize,
    pub objects: usize,
    pub bytes: u64,
    pub changed: bool,
    pub event_pages: usize,
    pub object_pages: usize,
    pub deferred: usize,
    pub deferred_bytes: u64,
    #[serde(default)]
    pub largest_deferred: u64,
}
impl Progress {
    fn defer(&mut self, bytes: u64) {
        self.deferred += 1;
        self.deferred_bytes = self.deferred_bytes.saturating_add(bytes);
        self.largest_deferred = self.largest_deferred.max(bytes);
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Address {
    pub project: Id,
    pub addr: EndpointAddr,
}
impl Address {
    pub fn to_ticket(&self) -> Result<String> {
        Ok(encode(&serde_json::to_vec(self)?))
    }
    pub fn from_ticket(s: &str) -> Result<Self> {
        ensure!(s.len() < 16384, "invalid contact");
        Ok(serde_json::from_slice(&decode(s)?)?)
    }
}

fn member(c: &Charter, endpoint: &str) -> bool {
    c.current()
        .grants
        .values()
        .any(|g| g.device.endpoint == endpoint && g.active(now()))
}
fn contact_key(project: &str) -> Id {
    format!("contacts/{project}")
}

/// Hints are scoped to known local projects. Coalesce bursts, including
/// those raised before the next poll, without scanning unrelated histories.
#[derive(Default)]
struct ProjectWake {
    pending: std::sync::Mutex<BTreeMap<Id, Sources>>,
    ready: Notify,
}

/// The immediate neighbor is a hint about which *existing* contact to
/// query, never authority to dial an address from a gossip message.
#[derive(Default)]
enum Sources {
    #[default]
    All,
    Neighbors(BTreeSet<EndpointId>),
}

impl Sources {
    fn includes(&self, endpoint: EndpointId) -> bool {
        match self {
            Self::All => true,
            Self::Neighbors(ids) => ids.contains(&endpoint),
        }
    }
}

impl ProjectWake {
    fn signal(&self, project: &str) {
        self.record(project, None);
    }
    fn signal_peer(&self, project: &str, endpoint: EndpointId) {
        self.record(project, Some(endpoint));
    }
    fn record(&self, project: &str, endpoint: Option<EndpointId>) {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let empty = pending.is_empty();
        let sources = pending
            .entry(project.into())
            .or_insert_with(|| Sources::Neighbors(BTreeSet::new()));
        match (endpoint, &mut *sources) {
            (None, _) => *sources = Sources::All,
            (Some(id), Sources::Neighbors(ids)) => {
                ids.insert(id);
                // Bound pending neighbor state to one project roster.
                if ids.len() > 256 {
                    *sources = Sources::All;
                }
            }
            (_, Sources::All) => {}
        }
        if empty {
            self.ready.notify_one();
        }
    }
    async fn targets(&self) -> BTreeMap<Id, Sources> {
        self.ready.notified().await;
        std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
    }
    async fn drain(&self) -> Vec<Id> {
        self.targets().await.into_keys().collect()
    }
}

#[derive(Clone)]
struct Server {
    db: Store,
    wake: Arc<ProjectWake>,
    lookup: MemoryLookup,
    slots: Arc<Semaphore>,
    relay: Option<RelayUrl>,
    loopback: Option<std::net::SocketAddr>,
    custom_network: bool,
    peer_lock: Arc<std::sync::Mutex<()>>,
    activity: activity::Activity,
}
impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Kithrail sync protocol")
    }
}
impl Server {
    fn save_peer(&self, a: &Address, seed_policy: Option<&str>) -> Result<()> {
        let _guard = self
            .peer_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("contact book unavailable"))?;
        let ch = self.db.charter(&a.project)?;
        let peer = a.addr.id.to_string();
        let me = self.db.identity();
        let check = |ch: &Charter| -> Result<()> {
            ensure!(
                member(ch, &peer) && me.device().endpoint != peer,
                "endpoint lacks an active grant"
            );
            if let Some(expected) = seed_policy {
                ensure!(
                    ch.head() == expected,
                    "project policy changed during contact recovery"
                );
                ch.current().execution_grant(&me.id(), now())?;
            }
            Ok(())
        };
        check(&ch)?;
        self.validate_address(&a.addr)?;
        let key = contact_key(&a.project);
        let mut addresses: Map<EndpointAddr> = self.db.local(&key)?.unwrap_or_default();
        if seed_policy.is_some() {
            // Manual pairings and learned addresses take precedence over a
            // possibly older invitation. Check under the same writer lock.
            if addresses.contains_key(&peer)
                || self
                    .cards(&ch)?
                    .values()
                    .any(|card| card.value.addr.id == a.addr.id)
            {
                return Ok(());
            }
        }
        if addresses.get(&peer) != Some(&a.addr) {
            if seed_policy.is_some() {
                // A simultaneous policy rotation can happen independently of
                // the contact lock. Check it in the contact write transaction.
                let mut next = addresses.clone();
                next.insert(peer.clone(), a.addr.clone());
                self.db
                    .set_local_if(&key, &addresses, &next, &a.project, |current, _| {
                        check(current)
                    })?;
            } else {
                addresses.insert(peer, a.addr.clone());
                self.db.set_local(&key, &addresses)?;
            }
            self.lookup.add_endpoint_info(a.addr.clone());
            self.wake.signal_peer(&a.project, a.addr.id);
        }
        Ok(())
    }

    async fn serve(&self, conn: &Connection) -> Result<()> {
        let other = conn.remote_id().to_string();
        let mut sent = 0u64;
        let mut inventory: Option<Inventory> = None;
        while let Ok((mut send, mut recv)) = conn.accept_bi().await {
            let raw = recv.read_to_end(64 * 1024).await?;
            let req: Request = serde_json::from_slice(&raw)?;
            let p = &req.project;
            let ch = self.db.charter(p)?;
            let mut blob = None;
            let active =
                member(&ch, &other) && ch.current().grant(&self.db.identity().id(), now()).is_ok();
            let answer = if active {
                ensure!(
                    self.db.reserve_peer_payload(raw.len() as u64)?,
                    "peer transfer allowance exhausted"
                );
                let snapshot = || {
                    inventory
                        .as_ref()
                        .filter(|state| state.project == *p)
                        .context("request an inventory for this project first")
                };
                match req.query {
                    Query::Index {
                        head,
                        contact,
                        known,
                        challenge,
                    } => {
                        ensure!(
                            contact.value.addr.id == conn.remote_id()
                                && contact.value.project == *p,
                            "contact mismatch"
                        );
                        let author = contact.value.author.clone();
                        self.learn(&ch, vec![*contact])?;
                        let contacts = self.referrals(&ch, &author, known)?;
                        let state = Inventory::new(&self.db, p, ch.head())?;
                        let summary = state.summary();
                        let confirmation = challenge
                            .filter(|nonce| valid_hash(nonce))
                            .map(|nonce| Box::new(state.confirm(&self.db, &author, nonce)));
                        inventory = Some(state);
                        Answer::Index {
                            confirmation,
                            policy: (head != ch.head()).then_some(ch),
                            summary,
                            contacts,
                            supports_wake: true,
                            activity: self.activity.snapshot(p),
                        }
                    }
                    // A concurrent invitation can advance the policy while a
                    // peer is reading pages. Never mix two policy revisions.
                    _ if snapshot()?.policy != ch.head() => {
                        inventory = None;
                        Answer::Refresh
                    }
                    Query::Wake => {
                        self.wake.signal_peer(p, conn.remote_id());
                        Answer::Acknowledged
                    }
                    Query::Page { index, objects } => snapshot()?.answer(index, objects)?,
                    Query::Records { ids } => {
                        ensure!(
                            ids.len() <= 16 && ids.iter().all(|s| valid_hash(s)),
                            "invalid event page"
                        );
                        Answer::Records(self.db.records(p, &ids)?)
                    }
                    Query::Blob { id, remaining } => {
                        ensure!(valid_hash(&id), "invalid object id");
                        let bytes = snapshot()?.object_len(&id).context("unreferenced object")?;
                        if bytes > remaining.min((512 * 1024 * 1024u64).saturating_sub(sent))
                            || !self.db.reserve_peer_payload(bytes)?
                        {
                            Answer::Deferred
                        } else {
                            let data = self.db.packet(p, &id)?;
                            ensure!(data.len() as u64 == bytes, "object changed during transfer");
                            sent += bytes;
                            // Only the authorized ciphertext is visible on the next BAO stream.
                            let temp = MemStore::new();
                            let tag = temp.add_bytes(data).await?;
                            let hash = tag.hash;
                            blob = Some((temp, tag));
                            Answer::Blob { hash, bytes }
                        }
                    }
                }
            } else if let Query::Index { head, .. } = &req.query
                && let Some(notice) = ch.revocation(&other, head)
            {
                Answer::Index {
                    confirmation: None,
                    policy: Some(notice),
                    summary: Summary::default(),
                    contacts: vec![],
                    supports_wake: false,
                    activity: vec![],
                }
            } else {
                Answer::Denied
            };
            let data = serde_json::to_vec(&answer)?;
            ensure!(data.len() <= PACKET_LIMIT, "manifest too large");
            ensure!(
                self.db.reserve_peer_payload(data.len() as u64)?,
                "peer transfer allowance exhausted"
            );
            send.write_all(&data).await?;
            send.finish()?;
            if let Some((temp, tag)) = blob {
                let mut pair = StreamPair::accept(conn, EventSender::DEFAULT).await?;
                let BlobRequest::Get(request) = pair.read_request().await? else {
                    bail!("expected blob GET")
                };
                ensure!(
                    request == GetRequest::blob(tag.hash) && member(&self.db.charter(p)?, &other),
                    "unexpected object or expired grant"
                );
                provider::handle_get(pair, (*temp).clone(), request).await?;
            }
        }
        Ok(())
    }
}
impl ProtocolHandler for Server {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        let Ok(_permit) = self.slots.clone().try_acquire_owned() else {
            connection.close(1u32.into(), b"busy");
            return Ok(());
        };
        if let Ok(Err(e)) = timeout(SESSION_LIMIT, self.serve(&connection)).await {
            tracing::debug!("sync closed: {e}");
        }
        connection.close(0u32.into(), b"closed");
        Ok(())
    }
}

struct Subscription {
    policy: Id,
    sender: GossipSender,
    listener: tokio::task::JoinHandle<()>,
}
impl Drop for Subscription {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

pub struct Peer {
    router: Router,
    server: Server,
    supervision: supervision::Service,
    offers: offers::Service,
    gossip: Gossip,
    topics: Mutex<BTreeMap<Id, Subscription>>,
}
impl Peer {
    pub async fn bind(db: Store, port: u16, relay: Option<RelayUrl>) -> Result<Self> {
        Self::listen(db, port, relay, false).await
    }
    /// Keep local interoperability rehearsals on the loopback interface.
    /// Use a separate history of UDP ports from a normal online service.
    pub async fn loopback(db: Store, port: u16) -> Result<Self> {
        Self::listen(db, port, None, true).await
    }
    pub fn loopback_only(&self) -> bool {
        self.server.loopback.is_some()
    }
    pub fn custom_network(&self) -> bool {
        self.server.custom_network
    }
    async fn listen(
        db: Store,
        port: u16,
        relay: Option<RelayUrl>,
        loopback_only: bool,
    ) -> Result<Self> {
        let lookup = MemoryLookup::new();
        let mode = if let Some(url) = relay.clone() {
            ensure!(
                url.to_string().starts_with("https://"),
                "only HTTPS relays are supported"
            );
            RelayMode::Custom(url.into())
        } else {
            RelayMode::Disabled
        };
        let secret = SecretKey::from_bytes(&db.identity().transport());
        // A restart of every peer must not invalidate all the saved tickets.
        // An explicitly supplied port is mandatory. Otherwise reuse both of
        // the last bound UDP ports, with an ephemeral fallback on collision.
        let sockets = if loopback_only {
            "network/loopback-ports"
        } else {
            "network/udp-ports"
        };
        let preferred: (u16, u16) = if port == 0 {
            db.local(sockets)?.unwrap_or_default()
        } else {
            (port, port)
        };
        let bind = |v4, v6| -> Result<_> {
            let builder = Endpoint::builder(presets::Minimal)
                .secret_key(secret.clone())
                .relay_mode(mode.clone())
                .address_lookup(lookup.clone())
                .clear_ip_transports()
                .bind_addr(std::net::SocketAddrV4::new(
                    if loopback_only {
                        std::net::Ipv4Addr::LOCALHOST
                    } else {
                        std::net::Ipv4Addr::UNSPECIFIED
                    },
                    v4,
                ))?;
            let builder = if loopback_only {
                builder
            } else {
                builder.bind_addr_with_opts(
                    std::net::SocketAddrV6::new(std::net::Ipv6Addr::UNSPECIFIED, v6, 0, 0),
                    BindOpts::default().set_is_required(false),
                )?
            };
            Ok(builder.bind())
        };
        let endpoint = match bind(preferred.0, preferred.1)?.await {
            Err(_) if port == 0 && preferred.0 != 0 => bind(0, 0)?.await?,
            result => result?,
        };
        if port == 0 {
            let bound = endpoint.bound_sockets();
            let v4 = bound
                .iter()
                .find(|a| a.is_ipv4())
                .context("no listening IPv4 socket")?
                .port();
            let v6 = bound
                .iter()
                .find(|a| a.is_ipv6())
                .map_or(0, std::net::SocketAddr::port);
            if (v4, v6) != preferred {
                db.set_local(sockets, &(v4, v6))?;
            }
        }
        ensure!(
            endpoint.id().to_string() == db.identity().device().endpoint,
            "endpoint key binding failed"
        );
        let gossip = Gossip::builder().spawn(endpoint.clone());
        let loopback = if loopback_only {
            let bound = endpoint.bound_sockets();
            ensure!(
                bound.len() == 1 && bound[0].ip().is_loopback(),
                "expected only a loopback listener"
            );
            Some(bound[0])
        } else {
            None
        };
        let server = Server {
            db,
            lookup,
            custom_network: loopback_only || relay.is_some() || port != 0,
            loopback,
            relay,
            wake: Arc::default(),
            slots: Arc::new(Semaphore::new(8)),
            peer_lock: Arc::new(std::sync::Mutex::new(())),
            activity: Default::default(),
        };
        let supervision = supervision::Service::new(server.db.clone());
        let offers = offers::Service::new(server.db.clone());
        let router = Router::builder(endpoint)
            .accept(ALPN, server.clone())
            .accept(supervision::PROTOCOL, supervision.clone())
            .accept(offers::PROTOCOL, offers.clone())
            .accept(iroh_gossip::ALPN, gossip.clone())
            .spawn();
        Ok(Self {
            router,
            server,
            supervision,
            offers,
            gossip,
            topics: Mutex::new(BTreeMap::new()),
        })
    }
    pub fn addr(&self) -> EndpointAddr {
        let addr = self.router.endpoint().addr();
        if let Some(socket) = self.server.loopback {
            EndpointAddr::new(addr.id).with_ip_addr(socket)
        } else {
            addr
        }
    }
    pub fn address(&self, project: &str) -> Address {
        Address {
            project: project.to_string(),
            addr: self.addr(),
        }
    }
    pub fn check_contact(&self, a: &Address) -> Result<()> {
        self.server.validate_address(&a.addr)
    }
    pub fn pair(&self, a: &Address) -> Result<()> {
        self.server.save_peer(a, None)
    }
    /// Recover a verified first contact without replacing a route installed
    /// independently while the original invitation was being processed.
    pub fn pair_if_absent(&self, a: &Address, expected_policy: &str) -> Result<()> {
        self.server.save_peer(a, Some(expected_policy))
    }
    pub fn contacts(&self, project: &str) -> Result<Vec<Address>> {
        let mut addresses: Map<EndpointAddr> = self
            .server
            .db
            .local(&contact_key(project))?
            .unwrap_or_default();
        let c = self.server.db.charter(project)?;
        c.current().grant(&self.server.db.identity().id(), now())?;
        for card in self.server.cards(&c)?.into_values() {
            addresses.insert(card.value.addr.id.to_string(), card.value.addr);
        }
        Ok(addresses
            .into_iter()
            .filter(|(k, addr)| member(&c, k) && self.server.validate_address(addr).is_ok())
            .map(|(_, addr)| Address {
                project: project.into(),
                addr,
            })
            .collect())
    }
    pub async fn notified(&self) -> Vec<Id> {
        self.server.wake.drain().await
    }
    /// Re-read signed membership and current contacts at delivery. A
    /// revoked or unknown sender cannot add a destination to the queue.
    pub async fn notified_contacts(&self) -> Vec<Address> {
        let mut addresses = Vec::new();
        for (project, sources) in self.server.wake.targets().await {
            if let Ok(contacts) = self.contacts(&project) {
                addresses.extend(contacts.into_iter().filter(|a| sources.includes(a.addr.id)));
            }
        }
        addresses
    }
    pub async fn subscribe(&self, p: &str) -> Result<()> {
        let ch = self.server.db.charter(p)?;
        let mut topics = self.topics.lock().await;
        if let Err(e) = ch.current().grant(&self.server.db.identity().id(), now()) {
            topics.remove(p);
            return Err(e);
        }
        let contacts = self.contacts(p)?;
        let mut peer_ids = vec![];
        for a in contacts {
            peer_ids.push(a.addr.id);
            self.server.lookup.add_endpoint_info(a.addr);
        }
        if let Some(topic) = topics.get(p)
            && topic.policy == ch.head()
            && !topic.listener.is_finished()
            && (peer_ids.is_empty() || topic.sender.join_peers(peer_ids.clone()).await.is_ok())
        {
            return Ok(());
        }
        topics.remove(p);
        let keys = ch.keys(self.server.db.identity())?;
        let topic = TopicId::from_bytes(blake3::derive_key(
            "dev.kithrail/gossip/v1",
            keys.last().unwrap(),
        ));
        let owner: EndpointId = ch
            .current()
            .grants
            .get(&ch.current().owner)
            .context("missing project owner")?
            .device
            .endpoint
            .parse()?;
        let (tx, mut rx) = self.gossip.subscribe(topic, peer_ids).await?.split();
        let wake = self.server.wake.clone();
        let project = p.to_owned();
        let task = tokio::spawn(async move {
            while let Some(Ok(hint)) = rx.next().await {
                // A new neighbor or dropped notification can both mean
                // signed records predate this connection. Fetch an inventory.
                match hint {
                    Hint::Lagged => wake.signal(&project),
                    Hint::NeighborUp(peer) => wake.signal_peer(&project, peer),
                    // Key rotation retires the old topic. Ask the known
                    // owner for the signed update, without treating a dropped
                    // connection as a revocation or polling every member.
                    Hint::NeighborDown(peer) if peer == owner => wake.signal_peer(&project, peer),
                    Hint::Received(m) if m.content.len() == 32 => {
                        wake.signal_peer(&project, m.delivered_from)
                    }
                    _ => {}
                }
            }
        });
        topics.insert(
            p.to_string(),
            Subscription {
                policy: ch.head(),
                sender: tx,
                listener: task,
            },
        );
        Ok(())
    }
    pub async fn announce(&self, p: &str, hash: &str) -> Result<()> {
        // A grant may expire or rotate between subscribe and announce.
        // A stale topic must not receive new activity hints.
        let tx = {
            let mut topics = self.topics.lock().await;
            let ch = self.server.db.charter(p)?;
            if let Err(e) = ch.current().grant(&self.server.db.identity().id(), now()) {
                topics.remove(p);
                return Err(e);
            }
            if topics.get(p).is_some_and(|topic| topic.policy != ch.head()) {
                topics.remove(p);
                bail!("gossip policy changed");
            }
            topics.get(p).map(|topic| topic.sender.clone())
        };
        if let Some(tx) = tx {
            // Revision counters overlap across nodes and start over on restart.
            // Gossip suppresses identical payloads, so never reuse the counter as a message ID.
            let hint = blake3::keyed_hash(&kithrail_identity::random_key(), hash.as_bytes());
            tx.broadcast(hint.as_bytes().to_vec().into()).await?;
        }
        Ok(())
    }
    pub async fn pull(&self, address: &Address) -> Result<Progress> {
        self.pull_limited(address, 512 * 1024 * 1024).await
    }
    pub async fn pull_limited(&self, address: &Address, max_bytes: u64) -> Result<Progress> {
        self.pull_controlled(address, || max_bytes).await
    }
    /// The inventory can take several round trips. A receiver may loosen
    /// its disk reserve and tighten its network budget in the same edit.
    /// Never authorize a packet using the old budget with the new free space.
    pub async fn pull_controlled(
        &self,
        address: &Address,
        budget: impl Fn() -> u64,
    ) -> Result<Progress> {
        timeout(
            SESSION_LIMIT,
            self.pull_inner(address, budget, exchange::IDLE),
        )
        .await
        .context("peer timeout")?
    }
    async fn pull_inner(
        &self,
        a: &Address,
        budget: impl Fn() -> u64,
        idle: Duration,
    ) -> Result<Progress> {
        let db = &self.server.db;
        let p = &a.project;
        let mut progress = Progress::default();
        let mut max_bytes = budget().min(512 * 1024 * 1024);
        let (session, needed) = self.inventory(a, &mut progress, idle).await?;
        for (id, advertised) in &needed {
            let cache = db.cache_remaining()?;
            // A higher limit takes effect only on the next pull. Observe a
            // smaller limit before requesting, streaming or accepting data.
            max_bytes = max_bytes.min(budget());
            let remaining = max_bytes.saturating_sub(progress.bytes).min(cache);
            if remaining < *advertised || !db.reserve_peer_payload(*advertised)? {
                progress.defer(*advertised);
                continue;
            }
            let (hash, bytes) = match session
                .request(Query::Blob {
                    id: id.clone(),
                    remaining,
                })
                .await?
            {
                Answer::Deferred => {
                    progress.defer(*advertised);
                    continue;
                }
                Answer::Blob { hash, bytes } => (hash, bytes),
                _ => bail!("object denied"),
            };
            ensure!(
                (48..=128 * 1024 * 1024 + 48).contains(&bytes)
                    && bytes == *advertised
                    && bytes <= remaining,
                "invalid object size"
            );
            max_bytes = max_bytes.min(budget());
            if bytes > max_bytes.saturating_sub(progress.bytes) {
                progress.defer(bytes);
                continue;
            }
            // Inspect the BAO stream length before allocating. A peer may lie
            // about the length on the independent inventory stream.
            let request = fsm::start(
                session.conn.clone(),
                GetRequest::blob(hash),
                Default::default(),
            );
            let fsm::ConnectedNext::StartRoot(root) = request.next().await?.next().await? else {
                bail!("missing root")
            };
            let (content, length) = root.next().next().await?;
            ensure!(length == bytes, "unexpected BAO stream length");
            let (end, packet) = content.concatenate_into_vec().await?;
            let fsm::EndBlobNext::Closing(done) = end.next() else {
                bail!("unexpected BAO child")
            };
            done.next().await?;
            ensure!(packet.len() as u64 == bytes, "object length mismatch");
            max_bytes = max_bytes.min(budget());
            progress.bytes += bytes;
            if progress.bytes > max_bytes {
                // In-flight bytes still count against the rolling allowance.
                progress.defer(bytes);
                continue;
            }
            db.accept_packet(p, id, &packet)?;
            progress.objects += 1;
        }
        session.conn.close(0u32.into(), b"synced");
        progress.changed |= progress.events + progress.objects > 0;
        Ok(progress)
    }
    pub async fn close(&self) -> Result<()> {
        self.topics.lock().await.clear();
        self.router.shutdown().await?;
        Ok(())
    }
}

#[cfg(test)]
#[tokio::test]
async fn notifications_are_scoped_and_coalesced_until_read() {
    let wake = ProjectWake::default();
    let a = SecretKey::from_bytes(&[1; 32]).public();
    let b = SecretKey::from_bytes(&[2; 32]).public();
    let other = SecretKey::from_bytes(&[3; 32]).public();
    for _ in 0..500 {
        wake.signal_peer("alpha", a);
        wake.signal_peer("alpha", b);
        wake.signal_peer("beta", a);
    }
    // A gap in one topic must widen only that project's catch-up.
    wake.signal("beta");
    wake.signal_peer("beta", b);
    let targets = wake.targets().await;
    assert_eq!(targets.len(), 2);
    assert!(targets["alpha"].includes(a) && targets["alpha"].includes(b));
    assert!(!targets["alpha"].includes(other));
    assert!(targets["beta"].includes(other));
    for _ in 0..500 {
        wake.signal("alpha");
        wake.signal("beta");
    }
    assert_eq!(wake.drain().await, ["alpha", "beta"]);
    assert!(
        timeout(Duration::from_millis(25), wake.drain())
            .await
            .is_err()
    );
    wake.signal("beta");
    assert_eq!(wake.drain().await, ["beta"]);
}
