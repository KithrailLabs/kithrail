//! Device signing, transport and envelope keys use separate domain-separated secrets.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use hpke::{
    Deserializable, Kem, OpModeR, OpModeS, Serializable, aead::ChaCha20Poly1305, kdf::HkdfSha256,
    kem::X25519HkdfSha256 as BoxKem,
};
use kithrail_core::{Device, Event, Grant, Id, Map, Policy, Role, digest, valid_hash};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub type Key = [u8; 32];
pub fn random_key() -> Key {
    let mut k = [0; 32];
    OsRng.fill_bytes(&mut k);
    k
}
pub fn encode(bytes: &[u8]) -> String {
    B64.encode(bytes)
}
pub fn decode(s: &str) -> Result<Vec<u8>> {
    Ok(B64.decode(s)?)
}
pub fn vault_set(name: &str, value: &str) -> Result<()> {
    keyring::Entry::new("dev.kithrail.node", name)?.set_password(value)?;
    Ok(())
}
/// First-time setup must not replace a key used by another local profile.
pub fn vault_create(name: &str, value: &str) -> Result<()> {
    create_entry(&keyring::Entry::new("dev.kithrail.node", name)?, value)
}
fn create_entry(entry: &keyring::Entry, value: &str) -> Result<()> {
    match entry.get_password() {
        Err(keyring::Error::NoEntry) => entry.set_password(value)?,
        Ok(existing) => {
            drop(Zeroizing::new(existing));
            bail!("credential already exists for this account");
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
pub fn vault_get(name: &str) -> Result<Zeroizing<String>> {
    let value = keyring::Entry::new("dev.kithrail.node", name)?
        .get_password()
        .context("credential unavailable in this device's key store")?;
    Ok(Zeroizing::new(value))
}
/// An unavailable or locked credential store is not an empty slot.
pub fn vault_optional(name: &str) -> Result<Option<Zeroizing<String>>> {
    match keyring::Entry::new("dev.kithrail.node", name)?.get_password() {
        Ok(value) => Ok(Some(Zeroizing::new(value))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => bail!("unlock this device's operating system credential store first"),
    }
}
pub fn vault_delete(name: &str) -> Result<()> {
    keyring::Entry::new("dev.kithrail.node", name)?.delete_credential()?;
    Ok(())
}

#[derive(Clone)]
pub struct Identity(Zeroizing<Key>);

impl Identity {
    pub fn new(seed: Key) -> Self {
        Self(Zeroizing::new(seed))
    }
    pub fn generate() -> Self {
        Self::new(random_key())
    }
    pub fn from_keyring(label: &str, create: bool) -> Result<Self> {
        let e = keyring::Entry::new("dev.kithrail.device", label)?;
        match e.get_password(){
            Ok(v)=>Self::from_recovery(&Zeroizing::new(v)),
            Err(keyring::Error::NoEntry) if create=>{
                let i=Self::generate();
                e.set_password(&i.recovery())?;
                ensure!(i.id()==Self::from_recovery(&Zeroizing::new(e.get_password()?))?.id(),"could not persist key");
                Ok(i)
            }
            Err(e)=>Err(e).context("device key unavailable. Unlock your key store or supply a private recovery key file"),
        }
    }
    /// Called only with the installation lock held and after validating the
    /// complete archive. Never replace a different device credential.
    pub fn enroll_recovered(&self, label: &str) -> Result<()> {
        let entry = keyring::Entry::new("dev.kithrail.device", label)?;
        match entry.get_password() {
            Ok(v) => ensure!(
                Self::from_recovery(&Zeroizing::new(v))?.id() == self.id(),
                "this profile already belongs to a different device"
            ),
            Err(keyring::Error::NoEntry) => entry.set_password(&self.recovery())?,
            Err(e) => return Err(e).context("unable to check the device credential store"),
        }
        ensure!(
            Self::from_keyring(label, false)?.id() == self.id(),
            "recovery key could not be confirmed"
        );
        Ok(())
    }
    pub fn recovery(&self) -> Zeroizing<String> {
        Zeroizing::new(encode(&*self.0))
    }
    pub fn from_recovery(s: &str) -> Result<Self> {
        let bytes = Zeroizing::new(decode(s.trim())?);
        Ok(Self::new(
            bytes
                .as_slice()
                .try_into()
                .context("invalid recovery key length")?,
        ))
    }
    fn derive(&self, label: &str) -> Key {
        blake3::derive_key(label, &*self.0)
    }
    fn signing(&self) -> SigningKey {
        SigningKey::from_bytes(&self.derive("dev.kithrail/sign/v1"))
    }
    pub fn transport(&self) -> Key {
        self.derive("dev.kithrail/transport/v1")
    }
    pub fn database(&self) -> Zeroizing<Key> {
        Zeroizing::new(self.derive("dev.kithrail/sqlcipher/v1"))
    }
    /// A portable reporting identity, separate from project and payment keys.
    pub fn workforce(&self) -> Zeroizing<Key> {
        Zeroizing::new(self.derive("dev.kithrail/computer-workforce/v1"))
    }
    /// Domain-separated, device-private commitment. Even predictable hardware
    /// and account details cannot be compared between different devices.
    /// Never return the key or pass agent-controlled text into this method.
    pub fn local_commitment<T: Serialize>(&self, domain: &str, value: &T) -> Id {
        let key = Zeroizing::new(self.derive("dev.kithrail/local-commitment/v1"));
        let bytes = Zeroizing::new(signing_bytes(domain, value));
        blake3::keyed_hash(&key, &bytes).to_hex().to_string()
    }
    fn box_pair(&self) -> (<BoxKem as Kem>::PrivateKey, <BoxKem as Kem>::PublicKey) {
        BoxKem::derive_keypair(&self.derive("dev.kithrail/hpke/v1"))
    }
    pub fn id(&self) -> Id {
        hex::encode(self.signing().verifying_key().as_bytes())
    }
    pub fn device(&self) -> Device {
        Device {
            id: self.id(),
            encryption: hex::encode(self.box_pair().1.to_bytes()),
            endpoint: hex::encode(
                SigningKey::from_bytes(&self.transport())
                    .verifying_key()
                    .as_bytes(),
            ),
        }
    }
    pub fn sign<T: Serialize>(&self, domain: &str, value: T) -> Signed<T> {
        let bytes = signing_bytes(domain, &value);
        Signed {
            value,
            signature: encode(&self.signing().sign(&bytes).to_bytes()),
        }
    }
    pub fn open(&self, context: &str, ciphertext: &str) -> Result<Vec<u8>> {
        let data = decode(ciphertext)?;
        ensure!(data.len() >= 48, "truncated envelope");
        let enc = <BoxKem as Kem>::EncappedKey::from_bytes(&data[..32])?;
        let mut ctx = hpke::setup_receiver::<ChaCha20Poly1305, HkdfSha256, BoxKem>(
            &OpModeR::Base,
            &self.box_pair().0,
            &enc,
            context.as_bytes(),
        )?;
        Ok(ctx.open(&data[32..], self.id().as_bytes())?)
    }
    pub fn direct(&self, project: &str, peer: &Device, text: &str) -> Result<String> {
        let info = format!("kithrail/dm/v1/{project}");
        let mut m = Map::new();
        for d in [peer, &self.device()] {
            m.insert(d.id.clone(), seal(d, &info, text.as_bytes())?);
        }
        Ok(format!("hpke1.{}", encode(&serde_json::to_vec(&m)?)))
    }
    pub fn read_direct(&self, project: &str, payload: &str) -> Result<String> {
        let data = decode(payload.strip_prefix("hpke1.").context("invalid message")?)?;
        let boxes: Map<String> = serde_json::from_slice(&data)?;
        Ok(String::from_utf8(self.open(
            &format!("kithrail/dm/v1/{project}"),
            boxes.get(&self.id()).context("private message")?,
        )?)?)
    }
}

pub fn seal(device: &Device, context: &str, bytes: &[u8]) -> Result<String> {
    let pk = <BoxKem as Kem>::PublicKey::from_bytes(&hex::decode(&device.encryption)?)?;
    let (enc, mut ctx) = hpke::setup_sender::<ChaCha20Poly1305, HkdfSha256, BoxKem>(
        &OpModeS::Base,
        &pk,
        context.as_bytes(),
    )?;
    let mut out = enc.to_bytes().to_vec();
    out.extend(ctx.seal(bytes, device.id.as_bytes())?);
    Ok(encode(&out))
}

fn signing_bytes<T: Serialize>(domain: &str, value: &T) -> Vec<u8> {
    serde_json::to_vec(&("kithrail-v1", domain, value)).expect("protocol type")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed<T> {
    pub value: T,
    pub signature: String,
}
impl<T: Serialize> Signed<T> {
    pub fn hash(&self) -> String {
        digest(self)
    }
    pub fn verify(&self, domain: &str, author: &str) -> Result<()> {
        ensure!(valid_hash(author), "invalid signer");
        let key = VerifyingKey::from_bytes(&hex::decode(author)?.as_slice().try_into()?)?;
        let sig = Signature::from_slice(&decode(&self.signature)?)?;
        key.verify_strict(&signing_bytes(domain, &self.value), &sig)
            .context("invalid signature")
    }
}

pub type Record = Signed<Event>;

/// Validate an operator's public signing point before requesting an
/// independent attestation. Possession still requires a strict signature.
pub fn check_operator_key(value: &str) -> Result<()> {
    ensure!(
        valid_hash(value),
        "expected a lowercase Ed25519 operator key"
    );
    let key = VerifyingKey::from_bytes(&hex::decode(value)?.as_slice().try_into()?)?;
    ensure!(!key.is_weak(), "invalid operator key");
    Ok(())
}

pub fn encrypt(key: &Key, context: &str, data: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    let mut res = nonce.to_vec();
    res.extend(
        XChaCha20Poly1305::new(key.into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: data,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("encryption failed"))?,
    );
    Ok(res)
}
pub fn decrypt(key: &Key, context: &str, data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() >= 40, "truncated object");
    XChaCha20Poly1305::new(key.into())
        .decrypt(
            XNonce::from_slice(&data[..24]),
            Payload {
                msg: &data[24..],
                aad: context.as_bytes(),
            },
        )
        .map_err(|_| anyhow::anyhow!("object authentication failed"))
}

/// Only the active epoch contains key envelopes. A recipient must be named in
/// the policy and possess its corresponding HPKE private key.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Charter {
    pub chain: Vec<Signed<Policy>>,
    pub envelopes: Map<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Invitation {
    pub recipient: Id,
    pub expires: u64,
    pub charter: Charter,
}

impl Charter {
    pub fn create(identity: &Identity, project: Id, time: u64) -> Result<Self> {
        let owner = identity.id();
        let g = Grant {
            device: identity.device(),
            role: Role::Owner,
            expires: 0,
            trusted: true,
        };
        let policy = Policy {
            version: 1,
            project,
            owner: owner.clone(),
            publisher: owner.clone(),
            epoch: 1,
            previous: String::new(),
            issued: time,
            grants: [(owner, g)].into(),
            history: vec![],
            key_digest: String::new(),
            allow_publish: false,
            public_reviews: None,
        };
        Self::issue(identity, vec![], policy, vec![])
    }
    fn issue(
        identity: &Identity,
        mut chain: Vec<Signed<Policy>>,
        mut policy: Policy,
        mut keys: Vec<Key>,
    ) -> Result<Self> {
        ensure!(policy.owner == identity.id(), "owner key required");
        let key = random_key();
        policy.key_digest = digest(&key);
        keys.push(key);
        policy.validate()?;
        let signed = identity.sign("policy", policy);
        let info = signed.hash();
        let data = Zeroizing::new(serde_json::to_vec(&keys)?);
        let mut envelopes = Map::new();
        for (node, grant) in &signed.value.grants {
            envelopes.insert(node.clone(), seal(&grant.device, &info, &data)?);
        }
        chain.push(signed);
        Ok(Self { chain, envelopes })
    }
    pub fn verify(&self, owner: &str) -> Result<()> {
        self.verify_recipient(owner, None)
    }
    /// A removed device can authenticate a signed revocation without getting
    /// the encrypted key envelopes of the remaining devices.
    pub fn verify_recipient(&self, owner: &str, recipient: Option<&str>) -> Result<()> {
        ensure!(
            !self.chain.is_empty() && self.chain.len() <= 4096,
            "invalid charter"
        );
        let mut prev = String::new();
        let mut issued = 0;
        for (i, s) in self.chain.iter().enumerate() {
            s.verify("policy", owner)?;
            let p = &s.value;
            ensure!(
                p.owner == owner
                    && p.project == self.chain[0].value.project
                    && p.previous == prev
                    && p.epoch == i as u64 + 1
                    && p.issued >= issued,
                "invalid policy chain"
            );
            p.validate()?;
            issued = p.issued;
            prev = s.hash();
        }
        let removed = recipient.is_some_and(|node| !self.current().grants.contains_key(node));
        ensure!(
            (removed && self.envelopes.is_empty())
                || self.envelopes.keys().eq(self.current().grants.keys()),
            "missing or unexpected recipient"
        );
        Ok(())
    }
    /// End the response at the first signed removal following the peer's
    /// known grant. It has no access to later memberships or activity.
    pub fn revocation(&self, endpoint: &str, head: &str) -> Option<Self> {
        let enrolled = |p: &Policy| p.grants.values().any(|g| g.device.endpoint == endpoint);
        let prior = self.chain.iter().position(|s| s.hash() == head)?;
        if !enrolled(&self.chain[prior].value) {
            return None;
        }
        let end = self
            .chain
            .iter()
            .enumerate()
            .skip(prior + 1)
            .find(|(_, s)| !enrolled(&s.value))?
            .0;
        Some(Self {
            chain: self.chain[..=end].to_vec(),
            envelopes: Map::new(),
        })
    }
    pub fn current(&self) -> &Policy {
        &self.chain.last().expect("verified policy").value
    }
    pub fn head(&self) -> Id {
        self.chain.last().expect("verified policy").hash()
    }
    pub fn keys(&self, identity: &Identity) -> Result<Zeroizing<Vec<Key>>> {
        let id = identity.id();
        let data = Zeroizing::new(identity.open(
            &self.head(),
            self.envelopes.get(&id).context("project access revoked")?,
        )?);
        let keys: Zeroizing<Vec<Key>> = Zeroizing::new(serde_json::from_slice(&data)?);
        ensure!(
            keys.len() == self.chain.len()
                && keys
                    .iter()
                    .zip(&self.chain)
                    .all(|(k, s)| digest(k) == s.value.key_digest),
            "invalid key commitments"
        );
        Ok(keys)
    }
    pub fn rotate(
        &self,
        identity: &Identity,
        at: u64,
        history: Vec<Id>,
        change: impl FnOnce(&mut Policy),
    ) -> Result<Self> {
        let mut p = self.current().clone();
        ensure!(
            p.issued <= at && p.owner == identity.id(),
            "invalid rotation"
        );
        p.issued = at;
        p.history = history;
        p.epoch += 1;
        p.previous = self.head();
        change(&mut p);
        p.grants.retain(|_, g| g.active(at));
        if let Some(roster) = &mut p.public_reviews {
            roster.prune(&p.grants);
        }
        let new = Self::issue(
            identity,
            self.chain.clone(),
            p,
            self.keys(identity)?.to_vec(),
        )?;
        new.verify(&identity.id())?;
        Ok(new)
    }
    pub fn invitation(&self, identity: &Identity, recipient: &str, expires: u64) -> Result<String> {
        ensure!(
            self.current().owner == identity.id() && self.current().grants.contains_key(recipient),
            "owner and current grant required"
        );
        let signed = identity.sign(
            "invite",
            Invitation {
                recipient: recipient.into(),
                expires,
                charter: self.clone(),
            },
        );
        Ok(encode(&serde_json::to_vec(&signed)?))
    }
    pub fn join(identity: &Identity, owner: &str, token: &str, at: u64) -> Result<Self> {
        ensure!(token.len() <= 8 * 1024 * 1024, "invitation too large");
        let ticket: Signed<Invitation> = serde_json::from_slice(&decode(token)?)?;
        ticket.verify("invite", owner)?;
        let v = ticket.value;
        if v.expires <= at || v.recipient != identity.id() {
            bail!("expired invitation or wrong recipient")
        }
        let charter = v.charter;
        charter.verify(owner)?;
        ensure!(
            charter.current().grant(&identity.id(), at)?.device == identity.device(),
            "device mismatch"
        );
        charter.keys(identity)?;
        Ok(charter)
    }
}

#[cfg(test)]
mod tests {
    /// Public test input generated with hpke 0.11 and ed25519-dalek 2.
    /// An update must preserve membership, old envelopes and device IDs.
    #[test]
    fn existing_device_opens_v1_envelope() -> anyhow::Result<()> {
        let test = super::Identity::new([7; 32]);
        assert_eq!(
            test.id(),
            "e53e83b85a8ecb6c03172694153d88ee5dfbf3e47733038dc2e3d4c87ef03856"
        );
        let envelope = concat!(
            "NZkTvZ5npf_St5vGwvIANs6zP9Cdxbp0sLd2N88Sswoe",
            "6HKMvBaxHNFPvOoVI3sTGPy4wFHKUArlVu-MFOSPuG8"
        );
        assert_eq!(
            test.open("interoperability", envelope)?,
            b"portable envelope"
        );
        Ok(())
    }
    use super::*;

    #[test]
    fn adding_a_new_provider_key_preserves_an_existing_credential() -> Result<()> {
        let entry =
            keyring::Entry::new_with_credential(Box::<keyring::mock::MockCredential>::default());
        create_entry(&entry, "first fixture")?;
        let error = create_entry(&entry, "second fixture")
            .unwrap_err()
            .to_string();
        assert!(!error.contains("fixture"));
        assert_eq!(entry.get_password()?, "first fixture");
        Ok(())
    }
    #[test]
    fn capability_and_rotation() -> Result<()> {
        let alice = Identity::generate();
        let bob = Identity::generate();
        let eve = Identity::generate();
        let p = Charter::create(&alice, "proj".into(), 10)?;
        let next = p.rotate(&alice, 11, vec![], |p| {
            p.grants.insert(
                bob.id(),
                Grant {
                    device: bob.device(),
                    role: Role::Contributor,
                    expires: 50,
                    trusted: false,
                },
            );
        })?;
        let ticket = next.invitation(&alice, &bob.id(), 20)?;
        assert!(Charter::join(&eve, &alice.id(), &ticket, 12).is_err());
        assert!(Charter::join(&bob, &eve.id(), &ticket, 12).is_err());
        assert!(Charter::join(&bob, &alice.id(), &ticket, 20).is_err());
        let joined = Charter::join(&bob, &alice.id(), &ticket, 12)?;
        assert_eq!(*joined.keys(&bob)?, *next.keys(&alice)?);
        let revoked = next.rotate(&alice, 13, vec![], |p| {
            p.grants.remove(&bob.id());
        })?;
        assert!(revoked.keys(&bob).is_err());
        let dm = alice.direct("proj", &bob.device(), "can you review?")?;
        assert_eq!(bob.read_direct("proj", &dm)?, "can you review?");
        assert!(eve.read_direct("proj", &dm).is_err());
        assert!(bob.read_direct("other", &dm).is_err());
        Ok(())
    }
    #[test]
    fn bound_ciphertext() -> Result<()> {
        let k = random_key();
        let mut data = encrypt(&k, "task", b"secret")?;
        assert!(decrypt(&k, "other", &data).is_err());
        data[24] ^= 1;
        assert!(decrypt(&k, "task", &data).is_err());
        Ok(())
    }
}
