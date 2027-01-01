//! Each device asks its own trusted disposable wallet for read-only access.
//! A copied address, a reward pairing, or a status report cannot enroll it.
use super::{Device, INVALID, Kind, Result, b64, bytes, check, decode, json, random};
use ed25519_dalek::{Signature as DeviceSignature, Signer, VerifyingKey};
use hpke::{
    Deserializable, Kem, OpModeR, OpModeS, Serializable, aead::ChaCha20Poly1305, kdf::HkdfSha256,
    kem::X25519HkdfSha256 as KemX,
};
use k256::ecdsa::{RecoveryId, Signature, VerifyingKey as WalletKey};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};
use zeroize::Zeroizing;

pub(crate) const APPROVAL: u64 = 30 * 86_400;
const REQUEST: u64 = 300;
const PURPOSE: &str = "Kithrail private testnet • Read-only workforce v1";
pub(crate) const ACCESS: &[u8] = b"dev.kithrail/fleet/owner-access/v1";
pub(crate) const SNAPSHOT: &[u8] = b"dev.kithrail/fleet/node-report/v1";

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    purpose: String,
    pub(crate) kind: Kind,
    pub(crate) device: String,
    pub(crate) recipient: String,
    nonce: String,
    pub(crate) issued_at: u64,
    pub(crate) expires_at: u64,
    proof: String,
}

/// Only this short, checked summary should appear in a trusted wallet prompt.
pub struct Preview {
    pub device: String,
    pub kind: Kind,
    pub expires_at: u64,
    pub access_until: u64,
}

impl Request {
    pub(crate) fn create(device: &Device, kind: Kind, at: u64) -> Result<Self> {
        let mut request = Self {
            purpose: PURPOSE.into(),
            device: device.id(),
            kind,
            recipient: device.recipient(),
            nonce: hex::encode(random::<32>()?),
            issued_at: at,
            expires_at: at.checked_add(REQUEST).ok_or(INVALID)?,
            proof: String::new(),
        };
        request.proof = b64(device.signer.sign(&request.message()?).to_bytes());
        request.validate(at, true)?;
        Ok(request)
    }

    // Bind the encryption recipient and device kind to the identity the
    // owner compares. A request can travel through an untrusted file picker.
    fn message(&self) -> Result<Vec<u8>> {
        json(&(
            "dev.kithrail/fleet/enrollment/v1",
            &self.purpose,
            self.kind,
            &self.device,
            &self.recipient,
            &self.nonce,
            self.issued_at,
            self.expires_at,
        ))
    }

    fn validate(&self, at: u64, pending: bool) -> Result<()> {
        check(
            self.purpose == PURPOSE
                && self.issued_at > 0
                && self.issued_at.checked_add(REQUEST) == Some(self.expires_at)
                && self.issued_at.checked_add(APPROVAL).is_some()
                && self.issued_at <= at
                && (!pending || at < self.expires_at),
        )?;
        bytes::<32>(&self.nonce)?;
        bytes::<32>(&self.recipient)?;
        let key = VerifyingKey::from_bytes(&bytes(&self.device)?).map_err(|_| INVALID)?;
        check(!key.is_weak())?;
        let signature =
            DeviceSignature::from_slice(&decode(&self.proof, 86)?).map_err(|_| INVALID)?;
        key.verify_strict(&self.message()?, &signature)
            .map_err(|_| INVALID)
    }

    fn read(raw: &str, at: u64) -> Result<Self> {
        check(raw.len() <= 4096)?;
        let req: Self = serde_json::from_str(raw).map_err(|_| INVALID)?;
        req.validate(at, true)?;
        Ok(req)
    }

    pub(crate) fn is_local(&self, d: &Device, kind: Kind) -> bool {
        self.device == d.id() && self.recipient == d.recipient() && self.kind == kind
    }

    pub(crate) fn pending(&self, now: u64) -> bool {
        self.issued_at <= now && now < self.expires_at
    }
}

pub fn preview(raw: &str, at: u64) -> Result<Preview> {
    let req = Request::read(raw, at)?;
    Ok(Preview {
        device: req.device,
        kind: req.kind,
        expires_at: req.expires_at,
        access_until: req.issued_at + APPROVAL,
    })
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scope {
    pub(crate) address: String,
    pub(crate) chain_id: u64,
    commitment: String,
}

impl Scope {
    fn validate(&self) -> Result<()> {
        check(self.chain_id >> 24 == 0x4b4954 && self.chain_id & 0xffffff != 0)?;
        bytes::<20>(self.address.strip_prefix("0x").ok_or(INVALID)?)?;
        bytes::<32>(&self.commitment)?;
        Ok(())
    }
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Permit {
    pub(crate) request: Request,
    pub(crate) scope: Scope,
    pub(crate) expires_at: u64,
    signature: String,
}

impl Permit {
    fn hash(&self) -> [u8; 32] {
        let r = &self.request;
        let text = format!(
            "{PURPOSE}\nWallet: {}\nChain ID: {}\nDevice type: {}\nDevice: {}\nEncryption key: {}\nNonce: {}\nRequested at: {}\nApprove by: {}\nView until: {}\nPrivate group: {}\nAllow encrypted device and agent status only. No transfers, spending, project access or control.",
            self.scope.address,
            self.scope.chain_id,
            r.kind.label(),
            r.device,
            r.recipient,
            r.nonce,
            r.issued_at,
            r.expires_at,
            self.expires_at,
            self.scope.commitment
        );
        let mut digest = Keccak256::new();
        digest.update(format!("\x19Ethereum Signed Message:\n{}", text.len()));
        digest.update(text.as_bytes());
        digest.finalize().into()
    }
    pub(crate) fn verify(&self, now: u64) -> Result<()> {
        self.request.validate(now, false)?;
        self.scope.validate()?;
        check(self.expires_at == self.request.issued_at + APPROVAL && now < self.expires_at)?;
        let value = bytes::<65>(&self.signature)?;
        check(matches!(value[64], 27 | 28))?;
        let sig = Signature::from_slice(&value[..64]).map_err(|_| INVALID)?;
        check(sig.normalize_s() == sig)?;
        let key = WalletKey::recover_from_prehash(
            &self.hash(),
            &sig,
            RecoveryId::try_from(value[64] - 27).map_err(|_| INVALID)?,
        )
        .map_err(|_| INVALID)?;
        let public = key.to_sec1_point(false);
        let address = Keccak256::digest(&public.as_bytes()[1..]);
        check(hex::encode(&address[12..]) == self.scope.address[2..])
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    permit: Permit,
    sealed: String,
}

/// Called only by a trusted signer after the owner has inspected the request.
/// The wallet supplies a chain-specific view key, never a signing seed. The
/// receipt wraps that key to the requesting installation. No bearer token.
pub fn authorize(
    raw: &str,
    at: u64,
    chain_id: u64,
    address: [u8; 20],
    view_key: &[u8; 32],
    sign: impl FnOnce(&[u8; 32]) -> Result<([u8; 64], bool)>,
) -> Result<String> {
    let request = Request::read(raw, at)?;
    check(*view_key != [0; 32])?;
    let scope = Scope {
        address: format!("0x{}", hex::encode(address)),
        chain_id,
        commitment: blake3::hash(view_key).to_hex().to_string(),
    };
    scope.validate()?;
    let mut permit = Permit {
        expires_at: request.issued_at + APPROVAL,
        scope,
        request,
        signature: String::new(),
    };
    let (sig, odd) = sign(&permit.hash())?;
    let mut bytes = sig.to_vec();
    bytes.push(27 + u8::from(odd));
    permit.signature = hex::encode(bytes);
    permit.verify(at)?;
    let sealed = wrap(&permit.request.recipient, ACCESS, &json(&permit)?, view_key)?;
    let text = serde_json::to_string(&Receipt { permit, sealed }).map_err(|_| INVALID)?;
    check(text.len() <= 4096)?;
    Ok(text)
}

pub(crate) fn accept(
    request: &Request,
    device: &Device,
    kind: Kind,
    raw: &str,
    at: u64,
) -> Result<(Permit, Zeroizing<[u8; 32]>)> {
    check(raw.len() <= 4096 && request.is_local(device, kind) && request.pending(at))?;
    let receipt: Receipt = serde_json::from_str(raw).map_err(|_| INVALID)?;
    check(receipt.permit.request == *request)?;
    receipt.permit.verify(at)?;
    let view_key = device.unwrap(&receipt.sealed, ACCESS, &json(&receipt.permit)?)?;
    check(blake3::hash(&*view_key).to_hex().as_str() == receipt.permit.scope.commitment)?;
    Ok((receipt.permit, view_key))
}

pub(crate) fn wrap(to: &str, purpose: &[u8], aad: &[u8], value: &[u8; 32]) -> Result<String> {
    let key = <KemX as Kem>::PublicKey::from_bytes(&bytes::<32>(to)?).map_err(|_| INVALID)?;
    let (enc, mut ctx) =
        hpke::setup_sender::<ChaCha20Poly1305, HkdfSha256, KemX>(&OpModeS::Base, &key, purpose)
            .map_err(|_| INVALID)?;
    let mut payload = enc.to_bytes().to_vec();
    payload.extend(ctx.seal(value, aad).map_err(|_| INVALID)?);
    Ok(b64(payload))
}

impl Device {
    pub(crate) fn recipient(&self) -> String {
        hex::encode(KemX::sk_to_pk(&self.decrypt).to_bytes())
    }
    pub(crate) fn unwrap(
        &self,
        wire: &str,
        purpose: &[u8],
        aad: &[u8],
    ) -> Result<Zeroizing<[u8; 32]>> {
        let payload = decode(wire, 108)?;
        check(payload.len() == 80)?;
        let enc = <KemX as Kem>::EncappedKey::from_bytes(&payload[..32]).map_err(|_| INVALID)?;
        let mut ctx = hpke::setup_receiver::<ChaCha20Poly1305, HkdfSha256, KemX>(
            &OpModeR::Base,
            &self.decrypt,
            &enc,
            purpose,
        )
        .map_err(|_| INVALID)?;
        let data = Zeroizing::new(ctx.open(&payload[32..], aad).map_err(|_| INVALID)?);
        let mut value = Zeroizing::new([0u8; 32]);
        check(data.len() == 32)?;
        value.copy_from_slice(&data);
        check(*value != [0; 32])?;
        Ok(value)
    }
}
