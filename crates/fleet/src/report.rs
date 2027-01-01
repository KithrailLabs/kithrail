//! The wallet-scoped secret hides discovery from the LAN. It cannot decrypt
//! activity by itself. Each report uses a fresh content key wrapped only to
//! current, independently authorized device keys. No HTTP or JSON-RPC input.
use super::{
    Agent, Device, FRESH, Fleet, INVALID, Kind, MAX_AGENTS, MAX_NODES, MAX_PACKET, Member, Node,
    OFF, PER_NODE, Permit, Result, Session, b64, bytes, check, decode,
    enrollment::{SNAPSHOT, wrap},
    json, random,
};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use ed25519_dalek::{Signature, Signer, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

const DISCOVERY: &[u8] = b"dev.kithrail/fleet/discovery/v1";
const SIGNED: &str = "dev.kithrail/fleet/signed-report/v1";

fn seal(key: &[u8; 32], data: &[u8], aad: &[u8]) -> Result<String> {
    let nonce = XNonce::from(random::<24>()?);
    let mut wire = nonce.to_vec();
    wire.extend(
        XChaCha20Poly1305::new(key.into())
            .encrypt(&nonce, Payload { msg: data, aad })
            .map_err(|_| INVALID)?,
    );
    Ok(b64(wire))
}

fn open(key: &[u8; 32], packet: &str, aad: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let wire = decode(packet, MAX_PACKET)?;
    let (iv, data) = wire.split_at_checked(24).ok_or(INVALID)?;
    let nonce = XNonce::try_from(iv).map_err(|_| INVALID)?;
    Ok(Zeroizing::new(
        XChaCha20Poly1305::new(key.into())
            .decrypt(&nonce, Payload { msg: data, aad })
            .map_err(|_| INVALID)?,
    ))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    permit: Permit,
    at: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    header: Header,
    // Ordered, signed recipient set. Each wrap is bound to the complete
    // sending permit and timestamp and uses the recipient's individual key.
    recipients: BTreeMap<String, String>,
    report: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    body: Body,
    signature: String,
}

impl Session {
    fn peer_limit(&self, id: &str, now: u64) -> Result<()> {
        check(!self.denied.contains(id) && self.permit.request.device != id)?;
        let others = self
            .peers
            .iter()
            .filter(|(key, p)| key.as_str() != id && now < p.permit.expires_at);
        check(others.count() < MAX_NODES - 1)
    }
    fn verify(&self, packet: &Packet, now: u64) -> Result<()> {
        let header = &packet.body.header;
        let p = &header.permit;
        let from = &p.request.device;
        check(
            p.scope == self.permit.scope
                && header.at <= now
                && now - header.at < FRESH
                && header.at >= self.permit.request.issued_at
                && now < p.expires_at,
        )?;
        self.peer_limit(from, now)?;
        if let Some(last) = self.peers.get(from) {
            check(
                last.seen < header.at
                    && (last.permit == *p || last.permit.request.issued_at < p.request.issued_at),
            )?;
        }
        check(
            packet.body.recipients.len() < MAX_NODES
                && packet.body.recipients.is_empty() == packet.body.report.is_none(),
        )?;
        let signature =
            Signature::from_slice(&decode(&packet.signature, 86)?).map_err(|_| INVALID)?;
        VerifyingKey::from_bytes(&bytes(from)?)
            .map_err(|_| INVALID)?
            .verify_strict(&json(&(SIGNED, &packet.body))?, &signature)
            .map_err(|_| INVALID)?;
        p.verify(header.at)
    }
}

impl Fleet {
    /// Avoid materializing project data when no other device is listening.
    pub fn has_recipient(&self, now: u64) -> bool {
        self.session.as_ref().is_some_and(|s| {
            now < s.permit.expires_at
                && s.peers.iter().any(|(id, p)| {
                    !s.denied.contains(id)
                        && now < p.permit.expires_at
                        && p.seen <= now
                        && now - p.seen < FRESH
                })
        })
    }

    /// Discovery-only until another wallet-approved installation is seen.
    /// The connection sends one bounded ASCII string. No agent can supply
    /// arbitrary message bodies, prompts or external resource references.
    pub fn publish(
        &self,
        device: &Device,
        kind: Kind,
        now: u64,
        agents: Vec<Agent>,
    ) -> Result<String> {
        let session = self
            .session
            .as_ref()
            .filter(|s| s.live(device, kind, now))
            .ok_or(OFF)?;
        let node = Node::build(device, kind, agents, now, session.permit.expires_at)?;
        let header = Header {
            permit: session.permit.clone(),
            at: now,
        };
        let aad = json(&header)?;
        let key = Zeroizing::new(random::<32>()?);
        let mut recipients = BTreeMap::new();
        for (id, p) in &session.peers {
            if now >= p.permit.expires_at
                || now < p.seen
                || now - p.seen >= FRESH
                || session.denied.contains(id)
            {
                continue;
            }
            recipients.insert(
                id.clone(),
                wrap(&p.permit.request.recipient, SNAPSHOT, &aad, &key)?,
            );
        }
        let report = if recipients.is_empty() {
            None
        } else {
            let data = Zeroizing::new(json(&node)?);
            Some(seal(&key, &data, &aad)?)
        };
        let body = Body {
            header,
            recipients,
            report,
        };
        let signature = b64(device.signer.sign(&json(&(SIGNED, &body))?).to_bytes());
        let data = Zeroizing::new(json(&Packet { body, signature })?);
        let wire = seal(&session.key, &data, DISCOVERY)?;
        check(wire.len() <= MAX_PACKET)?;
        Ok(wire)
    }

    /// Verify every field before replacing the last good report. A newer
    /// discovery alone does not turn an old, offline snapshot back into work.
    pub fn receive(&mut self, device: &Device, kind: Kind, now: u64, wire: &str) -> Result<()> {
        let session = self
            .session
            .as_mut()
            .filter(|s| s.live(device, kind, now))
            .ok_or(OFF)?;
        let plain = open(&session.key, wire, DISCOVERY)?;
        let packet: Packet = serde_json::from_slice(&plain).map_err(|_| INVALID)?;
        session.verify(&packet, now)?;
        let body = packet.body;
        let header = body.header;
        let id = header.permit.request.device.clone();
        let node = if let Some(wrapped) = body.recipients.get(&device.id()) {
            let aad = json(&header)?;
            let key = device.unwrap(wrapped, SNAPSHOT, &aad)?;
            let bytes = open(&key, body.report.as_ref().ok_or(INVALID)?, &aad)?;
            let node: Node = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            node.validate()?;
            check(
                node.id == id
                    && node.kind == header.permit.request.kind
                    && node.at == header.at
                    && now < node.expires_at
                    && node.expires_at <= header.permit.expires_at,
            )?;
            let existing: usize = session
                .peers
                .iter()
                .filter(|(other, p)| **other != id && now < p.permit.expires_at)
                .filter_map(|(_, p)| p.node.as_ref())
                .map(|n| n.agents.len())
                .sum();
            check(existing + node.agents.len() <= MAX_AGENTS - PER_NODE)?;
            Some(node)
        } else {
            session
                .peers
                .get(&id)
                .filter(|prev| prev.permit == header.permit)
                .and_then(|p| p.node.clone())
        };
        session.peers.retain(|_, p| now < p.permit.expires_at);
        session.peers.insert(
            id,
            Member {
                permit: header.permit,
                seen: header.at,
                node,
            },
        );
        Ok(())
    }
}
