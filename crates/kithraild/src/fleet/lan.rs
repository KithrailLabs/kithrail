//! Opt-in, link-local carrier for opaque fleet packets. Discovery does not
//! authorize a peer. Only Fleet::receive can authenticate and accept a report.
//! No command, wallet data, name or request body is exchanged over this port.

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use if_addrs::IfAddr;
use kithrail_fleet::{FRESH, MAX_NODES, MAX_PACKET};
use kithrail_store::Store;
use mdns_sd::{
    IfKind, IfPredicate, ResolvedService, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo,
};
use socket2::SockRef;
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpSocket},
    sync::{Semaphore, mpsc, watch},
    task::{JoinHandle, JoinSet},
    time::{MissedTickBehavior, interval, sleep, timeout},
};
use uuid::Uuid;

const SERVICE: &str = "_kithfleet._tcp.local.";
const POLL: Duration = Duration::from_secs(40);
// Independent polling avoids a permanent offset with another device's
// refresh. A report stamped in the future is still always rejected.
fn poll_after(sample: u8) -> Duration {
    Duration::from_secs(32 + u64::from(sample) * 17 / 256)
}
const IO_LIMIT: Duration = Duration::from_secs(4);
const MAX_LINKS: usize = 8;
const READERS: usize = 6;
const WRITERS_PER_LINK: usize = 4;
// A cancelled socket cannot cancel a running SQLCipher transaction. Keep
// those reservations bounded even across interface changes and restarts.
static RESERVATIONS: Semaphore = Semaphore::const_new(READERS + MAX_LINKS * WRITERS_PER_LINK);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Link {
    index: u32,
    ip: Ipv4Addr,
    mask: u32,
}

impl Link {
    fn new(index: u32, ip: Ipv4Addr, netmask: Ipv4Addr) -> Option<Self> {
        let mask = u32::from(netmask);
        let prefix = mask.leading_ones();
        let network = u32::from(ip) & mask;
        let broadcast = network | !mask;
        (index != 0
            && (8..=30).contains(&prefix)
            && mask == u32::MAX << (32 - prefix)
            && ip.is_private()
            && Ipv4Addr::from(network).is_private()
            && Ipv4Addr::from(broadcast).is_private()
            && u32::from(ip) != network
            && u32::from(ip) != broadcast)
            .then_some(Self { index, ip, mask })
    }

    fn admits(self, peer: Ipv4Addr) -> bool {
        let host = u32::from(peer) & !self.mask;
        peer.is_private()
            && peer != self.ip
            && host != 0
            && host != !self.mask
            && (u32::from(peer) & self.mask) == (u32::from(self.ip) & self.mask)
    }
}

fn links() -> Result<Vec<Link>> {
    let mut links: Vec<_> = if_addrs::get_if_addrs()?
        .into_iter()
        .filter(|i| i.is_oper_up() && !i.is_loopback() && !i.is_p2p())
        .filter_map(|i| match i.addr {
            IfAddr::V4(addr) => Link::new(i.index?, addr.ip, addr.netmask),
            _ => None,
        })
        .collect();
    links.sort_unstable();
    links.dedup();
    ensure!(
        links.len() <= MAX_LINKS,
        "Too many active private interfaces for the workforce view."
    );
    Ok(links)
}

fn valid(wire: &[u8]) -> bool {
    !wire.is_empty() && wire.len() <= MAX_PACKET && URL_SAFE_NO_PAD.decode(wire).is_ok()
}

// Every connection prepays the prefix and the full encoded body against the
// same device-wide allowance as project sync. Interrupted transfers stay paid.
async fn reserve_frame(db: &Arc<Store>, size: usize) -> Result<()> {
    ensure!(
        (1..=MAX_PACKET).contains(&size),
        "Invalid workforce packet size."
    );
    let slot = RESERVATIONS.try_acquire()?;
    let db = db.clone();
    let paid = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        db.reserve_peer_payload((size + size_of::<u32>()) as u64)
    })
    .await??;
    ensure!(
        paid,
        "Workforce frame exceeds the device transfer allowance."
    );
    Ok(())
}

// Network byte order, exactly one unpadded base64url frame, then EOF.
async fn read_frame(mut reader: impl AsyncRead + Unpin, db: &Arc<Store>) -> Result<String> {
    let size = reader.read_u32().await? as usize;
    reserve_frame(db, size).await?;
    let mut body = vec![0; size];
    reader.read_exact(&mut body).await?;
    ensure!(
        valid(&body) && reader.read(&mut [0]).await? == 0,
        "Invalid workforce frame."
    );
    String::from_utf8(body).context("Invalid workforce encoding.")
}

async fn write_frame(
    mut writer: impl AsyncWrite + Unpin,
    packet: &Packet,
    db: &Arc<Store>,
) -> Result<()> {
    let wire = &packet.wire;
    reserve_frame(db, wire.len()).await?;
    // A slow ledger or a sleeping host can make an otherwise valid offer
    // expire while the reservation is in flight.
    ensure!(
        packet.fresh(now()) && valid(wire.as_bytes()),
        "Invalid or expired workforce frame."
    );
    writer.write_u32(wire.len() as u32).await?;
    writer.write_all(wire.as_bytes()).await?;
    writer.shutdown().await?;
    Ok(())
}

struct Packet {
    at: u64,
    received: Instant,
    wire: String,
}

impl Packet {
    fn fresh(&self, current: u64) -> bool {
        self.at != 0
            && current.checked_sub(self.at).is_some_and(|age| age < FRESH)
            && self.received.elapsed() < Duration::from_secs(FRESH)
    }
}

type Offer = Option<Arc<Packet>>;

async fn send_current(
    writer: impl AsyncWrite + Unpin,
    mut offer: watch::Receiver<Offer>,
    db: Arc<Store>,
) {
    let Some(packet) = offer.borrow_and_update().clone() else {
        return;
    };
    let current = now();
    if !packet.fresh(current) {
        return;
    }
    let lifetime = Duration::from_secs(FRESH - (current - packet.at))
        .min(Duration::from_secs(FRESH).saturating_sub(packet.received.elapsed()));
    // A new offer, revocation, network change or drop invalidates unfinished
    // writes as well as future accepts. Partial frames cannot be consumed.
    tokio::select! {
        biased;
        _ = offer.changed() => {}
        _ = timeout(lifetime.min(IO_LIMIT), write_frame(writer, &packet, &db)) => {}
    }
}

async fn serve(
    listener: TcpListener,
    link: Link,
    expected: Vec<Link>,
    offer: watch::Receiver<Offer>,
    db: Arc<Store>,
) {
    let mut senders = JoinSet::new();
    loop {
        tokio::select! {
            _ = senders.join_next(), if !senders.is_empty() => {}
            accepted = listener.accept(), if senders.len() < WRITERS_PER_LINK => {
                let Ok((stream, SocketAddr::V4(peer))) = accepted else {
                    sleep(Duration::from_millis(250)).await;
                    continue;
                };
                if link.admits(*peer.ip()) && stream.set_ttl(1).is_ok() {
                    // Do not serve a connection from a changed interface in
                    // the short interval before the supervisor rebuilds it.
                    if !links().is_ok_and(|live| live == expected) { return; }
                    senders.spawn(send_current(stream, offer.clone(), db.clone()));
                }
                // Bound accepts even when every connection is immediately closed.
                sleep(Duration::from_millis(25)).await;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Peer {
    source: Ipv4Addr,
    target: SocketAddrV4,
}

fn peer(service: &ResolvedService, links: &[Link]) -> Option<Peer> {
    if !service.ty_domain.eq_ignore_ascii_case(SERVICE)
        || service.port < 1024
        || service.fullname.len() > 255
        || !service.txt_properties.is_empty()
    {
        return None;
    }
    // Only a literal A record received on the same directly connected
    // interface can supply an address. Never resolve an advertised hostname.
    service
        .addresses
        .iter()
        .filter_map(|addr| {
            let ScopedIp::V4(ip) = addr else { return None };
            let target = *ip.addr();
            if links.iter().any(|l| target == l.ip) {
                return None;
            }
            let source = links
                .iter()
                .find(|l| {
                    l.admits(target) && ip.interface_ids().iter().any(|id| id.index == l.index)
                })?
                .ip;
            Some(Peer {
                source,
                target: SocketAddrV4::new(target, service.port),
            })
        })
        .min()
}

async fn fetch(peer: Peer, db: &Arc<Store>) -> Result<String> {
    let socket = TcpSocket::new_v4()?;
    // Constrain even the initial connection to one hop. A more specific
    // system route must not carry a poll through an IP router.
    SockRef::from(&socket).set_ttl_v4(1)?;
    socket.bind((peer.source, 0).into())?;
    let stream = socket.connect(peer.target.into()).await?;
    ensure!(
        stream.local_addr()?.ip() == peer.source,
        "Private interface changed."
    );
    read_frame(stream, db).await
}

async fn poll(
    daemon: ServiceDaemon,
    mut events: mdns_sd::Receiver<ServiceEvent>,
    local: String,
    links: Vec<Link>,
    queue: mpsc::Sender<Packet>,
    db: Arc<Store>,
) {
    let mut peers = BTreeMap::<String, (Peer, Instant)>::new();
    let mut requests = JoinSet::new();
    let mut tick = interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut browse = Instant::now() + POLL;
    loop {
        tokio::select! {
            _ = requests.join_next(), if !requests.is_empty() => {}
            event = events.recv_async() => match event {
                Ok(ServiceEvent::ServiceResolved(resolved)) => {
                    if resolved.fullname.eq_ignore_ascii_case(&local) { continue; }
                    let name = resolved.fullname.to_ascii_lowercase();
                    let Some(address) = peer(&resolved, &links) else {
                        peers.remove(&name);
                        continue;
                    };
                    if let Some((prior, _)) = peers.get_mut(&name) {
                        *prior = address;
                    } else if peers.len() < MAX_NODES {
                        peers.insert(name, (address, Instant::now()));
                    }
                }
                Ok(ServiceEvent::ServiceRemoved(_, name)) => {
                    peers.remove(&name.to_ascii_lowercase());
                }
                Ok(_) => {}
                Err(_) => return,
            },
            _ = tick.tick() => {
                let at = Instant::now();
                if at >= browse {
                    // Replacing this one subscription also refreshes the
                    // discovery query after mDNS's normal backoff.
                    let Ok(next) = daemon.browse(SERVICE) else { return };
                    events = next;
                    browse = at + POLL;
                }
                for (address, due) in peers.values_mut() {
                    if requests.len() >= READERS || queue.capacity() == 0 { break; }
                    if *due > at { continue; }
                    *due = at + poll_after(Uuid::new_v4().as_bytes()[0]);
                    let peer = *address;
                    let queue = queue.clone();
                    let db = db.clone();
                    requests.spawn(async move {
                        if let Ok(Ok(wire)) = timeout(IO_LIMIT, fetch(peer, &db)).await {
                            let _ = queue.try_send(Packet {at:now(),received:Instant::now(),wire});
                        }
                    });
                }
            }
        }
    }
}

struct Discovery {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        let _ = self.daemon.stop_browse(SERVICE);
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

struct Network {
    links: Vec<Link>,
    offer: watch::Sender<Offer>,
    inbox: mpsc::Receiver<Packet>,
    tasks: JoinSet<()>,
    _discovery: Discovery,
}

fn announcement(ips: &[IpAddr], port: u16) -> Result<ServiceInfo> {
    let mut info = ServiceInfo::new(
        SERVICE,
        &Uuid::new_v4().to_string(),
        &format!("{}.local.", Uuid::new_v4()),
        ips,
        port,
        None,
    )?;
    info.set_interfaces(ips.iter().copied().map(IfKind::Addr).collect());
    info.set_host_ttl(FRESH as u32)?;
    info.set_other_ttl(FRESH as u32)?;
    Ok(info)
}

impl Network {
    fn start(links: Vec<Link>, db: &Arc<Store>) -> Result<Self> {
        let mut listeners = Vec::new();
        let mut port = 0;
        for &link in &links {
            let socket = TcpSocket::new_v4()?;
            SockRef::from(&socket).set_ttl_v4(1)?;
            socket.bind((link.ip, port).into())?;
            let listener = socket.listen(16)?;
            port = listener.local_addr()?.port();
            listeners.push((listener, link));
        }
        ensure!(port >= 1024, "No private workforce listener.");
        let ips: Vec<_> = links.iter().map(|link| IpAddr::V4(link.ip)).collect();
        let info = announcement(&ips, port)?;
        let discovery = Discovery {
            fullname: info.get_fullname().to_owned(),
            daemon: ServiceDaemon::new()?,
        };
        // Restrict discovery before registering or browsing. The supervisor
        // rebuilds on link changes, so never auto-add a newly seen network.
        discovery.daemon.disable_interface(IfKind::All)?;
        // mdns-sd promotes an address selector to the whole interface.
        // A predicate also excludes public aliases on a dual-address NIC.
        let allowed = links.clone();
        discovery
            .daemon
            .enable_interface(IfKind::Predicate(IfPredicate::new(move |intf| {
                allowed
                    .iter()
                    .any(|l| intf.index == Some(l.index) && intf.ip() == l.ip)
            })))?;
        discovery.daemon.set_ip_check_interval(0)?;
        discovery.daemon.register(info)?;
        let events = discovery.daemon.browse(SERVICE)?;
        let (offer, _) = watch::channel(None);
        let (queue, inbox) = mpsc::channel(MAX_NODES);
        let mut tasks = JoinSet::new();
        for (listener, link) in listeners {
            tasks.spawn(serve(
                listener,
                link,
                links.clone(),
                offer.subscribe(),
                db.clone(),
            ));
        }
        tasks.spawn(poll(
            discovery.daemon.clone(),
            events,
            discovery.fullname.clone(),
            links.clone(),
            queue,
            db.clone(),
        ));
        Ok(Self {
            links,
            offer,
            inbox,
            tasks,
            _discovery: discovery,
        })
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        self.offer.send_replace(None);
        self.tasks.abort_all();
    }
}

// All state including queued packets belongs to one set of network links.
// Rebuilding creates new sockets, anonymous labels and empty queues.
fn refresh(
    active: &mut Option<Network>,
    current: Result<Vec<Link>>,
    db: &Arc<Store>,
) -> Result<()> {
    if let (Some(net), Ok(links)) = (&mut *active, &current)
        && net.links == *links
        && net.tasks.try_join_next().is_none()
    {
        return Ok(());
    }
    *active = None;
    let links = current?;
    if !links.is_empty() {
        *active = Some(Network::start(links, db)?);
    }
    Ok(())
}

pub(super) struct Lan {
    db: Arc<Store>,
    active: Arc<Mutex<Option<Network>>>,
    monitor: JoinHandle<()>,
}

pub(super) fn open(db: Store) -> Result<Lan> {
    tokio::runtime::Handle::try_current().context("Workforce view requires the node runtime.")?;
    let db = Arc::new(db);
    let mut initial = None;
    refresh(&mut initial, links(), &db)?;
    let active = Arc::new(Mutex::new(initial));
    let network = Arc::downgrade(&active);
    let meter = db.clone();
    let monitor = tokio::spawn(async move {
        loop {
            sleep(Duration::from_secs(3)).await;
            let Some(active) = network.upgrade() else {
                break;
            };
            let Ok(mut net) = active.lock() else { break };
            let _ = refresh(&mut net, links(), &meter);
        }
    });
    Ok(Lan {
        db,
        active,
        monitor,
    })
}

impl Lan {
    pub(super) fn offer(&mut self, at: u64, wire: String) -> Result<()> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| anyhow::anyhow!("Workforce view stopped."))?;
        let packet = Packet {
            at,
            wire,
            received: Instant::now(),
        };
        if !packet.fresh(now()) || !valid(packet.wire.as_bytes()) {
            if let Some(net) = active.as_ref() {
                net.offer.send_replace(None);
            }
            anyhow::bail!("Invalid or expired workforce report.");
        }
        refresh(&mut active, links(), &self.db)?;
        if let Some(net) = active.as_ref() {
            net.offer.send_replace(Some(Arc::new(packet)));
        }
        Ok(())
    }

    pub(super) fn take(&mut self) -> Option<String> {
        let mut active = self.active.lock().ok()?;
        while let Ok(packet) = active.as_mut()?.inbox.try_recv() {
            if packet.fresh(now()) {
                // Never deliver an old queue while the link monitor is
                // between ticks, even immediately after waking from sleep.
                if links().is_ok_and(|live| active.as_ref().is_some_and(|net| live == net.links)) {
                    return Some(packet.wire);
                }
                *active = None;
                break;
            }
        }
        None
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        self.monitor.abort();
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodic_reads_are_staggered_without_missing_the_freshness_window() {
        let intervals = (0..=255)
            .map(poll_after)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(intervals.len(), 17);
        assert_eq!(intervals.first().unwrap().as_secs(), 32);
        assert_eq!(intervals.last().unwrap().as_secs(), 48);
        assert!(intervals.last().unwrap().as_secs() * 2 + IO_LIMIT.as_secs() < FRESH);
    }
    use kithrail_identity::Identity;
    use kithrail_store::PhysicalLimits;
    use mdns_sd::{InterfaceId, ScopedIpV4};

    const LOCAL: Ipv4Addr = Ipv4Addr::new(192, 168, 7, 14);
    const PEER: Ipv4Addr = Ipv4Addr::new(192, 168, 7, 20);
    const MASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 0);

    fn meter() -> Result<(tempfile::TempDir, Arc<Store>)> {
        let home = tempfile::tempdir()?;
        let store = Store::open(home.path().join("profile"), Identity::generate())?;
        Ok((home, Arc::new(store)))
    }

    fn report(wire: &str) -> Packet {
        Packet {
            at: now(),
            wire: wire.into(),
            received: Instant::now(),
        }
    }

    #[test]
    fn only_direct_private_unicast_hosts_are_eligible() {
        let link = Link::new(2, LOCAL, MASK).unwrap();
        assert!(link.admits(PEER));
        for ip in [
            LOCAL,
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::new(169, 254, 1, 2),
            Ipv4Addr::new(192, 168, 7, 0),
            Ipv4Addr::new(192, 168, 7, 255),
            Ipv4Addr::new(192, 168, 8, 3),
            Ipv4Addr::new(10, 0, 0, 3),
            Ipv4Addr::new(203, 0, 113, 5),
        ] {
            assert!(!link.admits(ip));
        }
        for ip in [
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(169, 254, 1, 1),
            Ipv4Addr::new(172, 32, 0, 1),
            Ipv4Addr::new(203, 0, 113, 5),
        ] {
            assert!(Link::new(2, ip, MASK).is_none());
        }
        for mask in [
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::new(255, 0, 0, 0),
            Ipv4Addr::new(255, 0, 255, 0),
            Ipv4Addr::BROADCAST,
        ] {
            assert!(Link::new(2, LOCAL, mask).is_none());
        }
    }

    #[test]
    fn anonymous_discovery_needs_an_on_link_a_record_and_matching_interface() -> Result<()> {
        let link = Link::new(2, LOCAL, MASK).unwrap();
        let service = announcement(&[PEER.into()], 48000)?;
        let instance = service
            .get_fullname()
            .strip_suffix("._kithfleet._tcp.local.")
            .unwrap();
        let host = service.get_hostname().strip_suffix(".local.").unwrap();
        assert_ne!(Uuid::parse_str(instance)?, Uuid::parse_str(host)?);
        assert!(service.get_properties().is_empty());
        let mut resolved = service.as_resolved_service();
        // An A record without an ingress interface is not actionable.
        assert_eq!(peer(&resolved, &[link]), None);
        let addr = |ip, index| {
            ScopedIp::V4(ScopedIpV4::new(
                ip,
                InterfaceId {
                    name: "fixture".to_string(),
                    index,
                },
            ))
        };
        for hint in [
            addr(PEER, 3),
            addr(LOCAL, 2),
            addr(Ipv4Addr::new(192, 168, 6, 20), 2),
            addr(Ipv4Addr::new(203, 0, 113, 5), 2),
        ] {
            resolved.addresses = [hint].into();
            assert_eq!(peer(&resolved, &[link]), None);
        }
        resolved.addresses = [addr(PEER, 2)].into();
        assert_eq!(
            peer(&resolved, &[link]),
            Some(Peer {
                source: LOCAL,
                target: SocketAddrV4::new(PEER, 48000)
            })
        );
        resolved.port = 0;
        assert_eq!(peer(&resolved, &[link]), None);
        Ok(())
    }

    #[tokio::test]
    async fn framing_checks_the_exact_size_encoding_and_eof() -> Result<()> {
        let (_home, db) = meter()?;
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &report("AA_-"), &db).await?;
        assert_eq!(bytes, b"\0\0\0\x04AA_-");
        assert_eq!(read_frame(bytes.as_slice(), &db).await?, "AA_-");
        for invalid in [
            b"".as_slice(),
            b"\0\0\0\0",
            b"\0\0\0\x04abc",
            b"\0\0\0\x02AA!",
            b"\0\0\0\x04AA==",
            b"\0\0\0\x01A",
            b"\0\0\0\x02AB",
            b"\0\0\0\x04///+",
            b"\0\0\0\x02\xff\xff",
            b"\0\0\0\x04AA\nB",
        ] {
            assert!(read_frame(invalid, &db).await.is_err());
        }
        let max = "A".repeat(MAX_PACKET);
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &report(&max), &db).await?;
        assert_eq!(read_frame(bytes.as_slice(), &db).await?, max);
        assert!(
            read_frame(&((MAX_PACKET + 1) as u32).to_be_bytes()[..], &db)
                .await
                .is_err()
        );
        assert!(
            write_frame(Vec::new(), &report(&(max + "AAAA")), &db)
                .await
                .is_err()
        );
        let (mut writer, reader) = tokio::io::duplex(16);
        writer.write_all(b"\0\0\0\x02AA").await?;
        assert!(
            timeout(Duration::from_millis(20), read_frame(reader, &db))
                .await
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn project_sync_and_both_frame_directions_share_one_prepaid_allowance() -> Result<()> {
        let (_home, db) = meter()?;
        let limits = db.physical_limits()?;
        db.configure_physical_limits(
            limits["expected"].as_str().unwrap(),
            PhysicalLimits {
                power: None,
                peer_mib_per_minute: Some(1),
            },
        )?;
        // Leave three eight-byte frames after ordinary project traffic.
        assert!(db.reserve_peer_payload((1 << 20) - 24)?);
        assert!(read_frame(&u32::MAX.to_be_bytes()[..], &db).await.is_err());
        assert_eq!(db.physical_limits()?["payload_remaining"], 24);
        let mut output = Vec::new();
        write_frame(&mut output, &report("AA_-"), &db).await?;
        assert_eq!(db.physical_limits()?["payload_remaining"], 16);
        assert_eq!(read_frame(output.as_slice(), &db).await?, "AA_-");
        assert_eq!(db.physical_limits()?["payload_remaining"], 8);
        // A truncated transfer cannot refund the prepayment to a later retry.
        assert!(read_frame(&output[..5], &db).await.is_err());
        assert_eq!(db.physical_limits()?["payload_remaining"], 0);
        assert!(!db.reserve_peer_payload(1)?);
        let (_tx, rx) = watch::channel(packet(now()));
        for _ in 0..2 {
            let mut body = output.as_slice();
            assert!(read_frame(&mut body, &db).await.is_err());
            assert_eq!(body, b"AA_-", "only the size prefix may be read");
            let mut denied = Vec::new();
            send_current(&mut denied, rx.clone(), db.clone()).await;
            assert!(denied.is_empty(), "no prefix or body may be sent");
        }
        Ok(())
    }

    fn packet(at: u64) -> Offer {
        Some(Arc::new(Packet {
            at,
            wire: "AA_-".into(),
            received: Instant::now(),
        }))
    }

    #[tokio::test]
    async fn expiry_and_withdrawal_stop_future_and_pending_writes() -> Result<()> {
        let (_home, db) = meter()?;
        for at in [now() - FRESH, now() + FRESH, 0] {
            let (_tx, rx) = watch::channel(packet(at));
            let mut wire = Vec::new();
            send_current(&mut wire, rx, db.clone()).await;
            assert!(wire.is_empty());
        }
        let (tx, rx) = watch::channel(packet(now()));
        let (writer, mut reader) = tokio::io::duplex(1);
        let sender = tokio::spawn(send_current(writer, rx.clone(), db.clone()));
        // One byte guarantees the producer is in flight, with insufficient
        // space to complete the prefix before withdrawal.
        timeout(IO_LIMIT, reader.read_u8()).await??;
        tx.send_replace(None);
        timeout(IO_LIMIT, sender).await??;
        let mut remaining = Vec::new();
        reader.read_to_end(&mut remaining).await?;
        assert!(remaining.len() < 3);
        let mut wire = Vec::new();
        send_current(&mut wire, rx, db.clone()).await;
        assert!(wire.is_empty());
        let (tx, rx) = watch::channel(packet(now()));
        drop(tx);
        send_current(&mut wire, rx, db.clone()).await;
        assert!(wire.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn tcp_loopback_sends_one_frame_without_client_bytes() -> Result<()> {
        // No host interface enumeration, private LAN sockets or multicast.
        let (_home, db) = meter()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let peer = Peer {
            source: Ipv4Addr::LOCALHOST,
            target: SocketAddrV4::new(Ipv4Addr::LOCALHOST, listener.local_addr()?.port()),
        };
        let (_tx, rx) = watch::channel(packet(now()));
        let server = async {
            let (mut stream, _) = listener.accept().await?;
            send_current(&mut stream, rx, db.clone()).await;
            assert_eq!(stream.read(&mut [0]).await?, 0);
            Ok::<(), anyhow::Error>(())
        };
        let ((), body) = timeout(IO_LIMIT, async {
            tokio::try_join!(server, fetch(peer, &db))
        })
        .await??;
        assert_eq!(body, "AA_-");
        Ok(())
    }
}
