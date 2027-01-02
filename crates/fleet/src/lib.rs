//! Read-only status exchange for devices approved by one disposable owner.
//! This crate has no sockets, wallet keys, task commands or filesystem access.
//! Keep Fleet inside the caller's encrypted store. Only View is for display.
#![forbid(unsafe_code)]

mod enrollment;
pub mod projection;
mod report;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ed25519_dalek::SigningKey;
use enrollment::{Permit, Request};
pub use enrollment::{Preview, Receipt, authorize, preview};
use hpke::{Kem, kem::X25519HkdfSha256 as KemX};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::{Zeroize, Zeroizing};

pub const MAX_PACKET: usize = 98_304;
pub const FRESH: u64 = 120;
pub const MAX_NODES: usize = 32;
pub const PER_NODE: usize = 128;
const MAX_AGENTS: usize = 2048;
const INVALID: &str = "Invalid, outdated or unrelated workforce report.";
const OFF: &str = "Approve this device for the private workforce view first.";
type Result<T> = std::result::Result<T, &'static str>;
fn check(value: bool) -> Result<()> {
    value.then_some(()).ok_or(INVALID)
}
fn json<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| INVALID)
}
fn bytes<const N: usize>(text: &str) -> Result<[u8; N]> {
    check(
        text.len() == N * 2
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
    )?;
    let mut out = [0; N];
    hex::decode_to_slice(text, &mut out).map_err(|_| INVALID)?;
    check(out != [0; N])?;
    Ok(out)
}
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|_| "Device randomness is unavailable.")?;
    Ok(out)
}
fn b64(data: impl AsRef<[u8]>) -> String {
    B64.encode(data)
}
fn decode(data: &str, max: usize) -> Result<Vec<u8>> {
    check(!data.is_empty() && data.len() <= max)?;
    B64.decode(data).map_err(|_| INVALID)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Computer,
    Phone,
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Computer => "Computer",
            Self::Phone => "Phone",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    Claimed,
    Working,
    Validating,
    Reviewing,
    Blocked,
    Paused,
    Waiting,
    Completed,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub state: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub at: u64,
    pub expires_at: u64,
    pub agents: Vec<Agent>,
}

/// Only permit names, never arbitrary project titles, file paths or activity text.
pub fn display_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value.trim() == value
        && value.chars().any(char::is_alphanumeric)
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\'' | '.' | '’'))
}

impl Node {
    fn build(device: &Device, kind: Kind, agents: Vec<Agent>, at: u64, limit: u64) -> Result<Self> {
        let id = device.id();
        let name = format!("{} {}", kind.label(), &id[..8]);
        let value = Self {
            id,
            name,
            kind,
            at,
            expires_at: limit.min(at.saturating_add(FRESH)),
            agents,
        };
        value.validate()?;
        Ok(value)
    }
    fn validate(&self) -> Result<()> {
        check(
            display_name(&self.name)
                && self.at > 0
                && self.expires_at > self.at
                && self.expires_at - self.at <= FRESH
                && self.agents.len() <= PER_NODE,
        )?;
        bytes::<32>(&self.id)?;
        let mut seen = BTreeSet::new();
        for agent in &self.agents {
            check(seen.insert(bytes::<32>(&agent.id)?) && display_name(&agent.name))?;
            if agent.state == Phase::Unknown {
                check(
                    agent.project.is_none()
                        && agent.updated_at.is_none()
                        && agent.done.is_none()
                        && agent.total.is_none(),
                )?;
            }
            if let Some(project) = &agent.project {
                let hash = project.strip_prefix("Project ").ok_or(INVALID)?;
                check(
                    hash.len() == 8
                        && hash
                            .bytes()
                            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f')),
                )?;
            }
            if let Some(t) = agent.updated_at {
                check(t > 0 && t <= self.at)?;
            }
            match (agent.done, agent.total) {
                (None, None) => (),
                (Some(done), Some(total)) if total > 0 && done <= total => (),
                _ => return Err(INVALID),
            }
        }
        Ok(())
    }
    fn redact(&mut self, expired: bool) {
        for a in &mut self.agents {
            if expired || a.state == Phase::Unknown {
                a.state = Phase::Unknown;
                a.done = None;
                a.total = None;
                a.project = None;
                a.updated_at = None;
            }
        }
    }
    fn at_time(&self, now: u64) -> Self {
        let mut node = self.clone();
        node.redact(now < self.at || now >= self.expires_at);
        node
    }
}

#[derive(Serialize)]
pub struct View {
    pub enabled: bool,
    pub local_id: String,
    pub expires_at: Option<u64>,
    pub nodes: Vec<Node>,
    pub pending: Option<String>,
}

/// A domain-separated device identity, never the wallet or organization key.
pub struct Device {
    signer: SigningKey,
    decrypt: <KemX as Kem>::PrivateKey,
}
impl Device {
    pub fn new(seed: &[u8; 32]) -> Result<Self> {
        check(*seed != [0; 32])?;
        let signing = Zeroizing::new(blake3::derive_key(
            "dev.kithrail/fleet/device-sign/v1",
            seed,
        ));
        let encryption = Zeroizing::new(blake3::derive_key(
            "dev.kithrail/fleet/device-hpke/v1",
            seed,
        ));
        Ok(Self {
            signer: SigningKey::from_bytes(&signing),
            decrypt: KemX::derive_keypair(&encryption[..]).0,
        })
    }
    pub fn id(&self) -> String {
        hex::encode(self.signer.verifying_key().to_bytes())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    permit: Permit,
    seen: u64,
    node: Option<Node>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    permit: Permit,
    key: [u8; 32],
    peers: BTreeMap<String, Member>,
    denied: BTreeSet<String>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.key.zeroize()
    }
}
impl Session {
    fn live(&self, device: &Device, kind: Kind, now: u64) -> bool {
        self.permit.request.is_local(device, kind)
            && self.permit.request.issued_at <= now
            && now < self.permit.expires_at
    }
}

/// Serialize only into protected local storage. There is intentionally no
/// Clone or Debug implementation. Re-enrollment discards the previous scope.
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fleet {
    pending: Option<Request>,
    session: Option<Session>,
}

impl Fleet {
    /// Persist a crossed deadline before returning the next saved view.
    /// This modifies only the local cache. Keep device and agent labels
    /// and the peer's replay boundary until a newer signed report arrives.
    /// Repeated polls without a transition need no storage writes.
    pub fn retire_expired(&mut self, now: u64) -> bool {
        let mut changed = self.pending.as_ref().is_some_and(|p| now >= p.expires_at);
        if changed {
            self.pending = None;
        }
        let Some(session) = &mut self.session else {
            return changed;
        };
        if now >= session.permit.expires_at {
            self.session = None;
            return true;
        }
        session.peers.retain(|_, peer| {
            if now >= peer.permit.expires_at {
                changed = true;
                return false;
            }
            if let Some(node) = &mut peer.node
                && node.expires_at > node.at
                && now >= node.expires_at
            {
                // A zero lifetime is local-only and can never pass wire
                // validation. Every client will count the row as unconfirmed
                // even if its wall clock moves back into the original window.
                node.expires_at = node.at;
                node.redact(true);
                changed = true;
            }
            true
        });
        changed
    }

    pub fn matches_account(&self, chain: u64, address: &str) -> bool {
        self.session.as_ref().is_some_and(|s| {
            s.permit.scope.chain_id == chain && s.permit.scope.address.eq_ignore_ascii_case(address)
        })
    }

    pub fn prepare(&mut self, device: &Device, kind: Kind, now: u64) -> Result<String> {
        if self.enabled(device, kind, now) {
            return Err("Forget the current workforce before switching wallets.");
        }
        let request = Request::create(device, kind, now)?;
        let text = serde_json::to_string(&request).map_err(|_| INVALID)?;
        self.session = None;
        self.pending = Some(request);
        Ok(text)
    }

    pub fn enable(
        &mut self,
        device: &Device,
        kind: Kind,
        receipt: &str,
        now: u64,
        expected: Option<(u64, &str)>,
    ) -> Result<()> {
        let req = self.pending.as_ref().ok_or(OFF)?;
        let (permit, key) = enrollment::accept(req, device, kind, receipt, now)?;
        if let Some((chain, owner)) = expected {
            check(
                permit.scope.address.eq_ignore_ascii_case(owner) && permit.scope.chain_id == chain,
            )?;
        }
        self.pending = None;
        self.session = Some(Session {
            permit,
            key: *key,
            peers: BTreeMap::new(),
            denied: BTreeSet::new(),
        });
        Ok(())
    }

    pub fn disable(&mut self) {
        *self = Self::default()
    }

    pub fn enabled(&self, device: &Device, kind: Kind, now: u64) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.live(device, kind, now))
    }

    /// Drop cached reports and stop addressing new encrypted payloads to a peer.
    /// This is a local block. Other publishers enforce their own block lists.
    pub fn block(&mut self, device: &Device, kind: Kind, now: u64, id: &str) -> Result<()> {
        let s = self
            .session
            .as_mut()
            .filter(|s| s.live(device, kind, now))
            .ok_or(OFF)?;
        check(s.denied.len() < 256 && s.peers.contains_key(id))?;
        s.peers.remove(id);
        s.denied.insert(id.into());
        Ok(())
    }

    pub fn view(&self, device: &Device, kind: Kind, now: u64, agents: Vec<Agent>) -> Result<View> {
        let mut view = View {
            local_id: device.id(),
            nodes: vec![],
            enabled: false,
            expires_at: None,
            pending: None,
        };
        if let Some(s) = &self.session
            && s.live(device, kind, now)
        {
            view.enabled = true;
            view.expires_at = Some(s.permit.expires_at);
            view.nodes
                .push(Node::build(device, kind, agents, now, s.permit.expires_at)?);
            for peer in s.peers.values() {
                if let Some(node) = &peer.node
                    && peer.permit.request.issued_at <= now
                    && now < peer.permit.expires_at
                {
                    view.nodes.push(node.at_time(now));
                }
            }
        } else if let Some(pending) = &self.pending
            && pending.is_local(device, kind)
            && pending.pending(now)
        {
            view.expires_at = Some(pending.expires_at);
            view.pending = Some(serde_json::to_string(pending).map_err(|_| INVALID)?);
        }
        Ok(view)
    }
}
