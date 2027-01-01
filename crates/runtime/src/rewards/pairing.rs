//! Typed, expiring proof that an EVM wallet approved this device as a reward
//! destination. An EIP-191 signature cannot authorize a transaction here.
//! The signing device is never passed to the daemon, provider or dashboard.
use super::*;
use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
use kithrail_identity::{Identity, Signed};
use sha3::{Digest, Keccak256};

pub(super) const DOMAIN: &str = "kithrail/private-wallet-pair/v1";
const LIFETIME: u64 = 600;
/// Explicitly pinned on the wallet owner's machine before any challenge.
/// The verifier key is local, unrelated to the wallet and to consensus.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractProfile {
    pub network: String,
    pub chain_id: u64,
    pub address: String,
    pub code_hash: String,
    pub verifier: String,
}

/// An authorization for one device on one account. No signer identities,
/// raw signatures, wallet policy or reusable payment approvals enter Core.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractConsent {
    pub challenge: String,
    pub observed_at: u64,
    pub height: u64,
    pub block: String,
    pub state_root: String,
    pub signature_commitment: String,
}

const PROFILE: &str = "kithrail/contract-verifier/v1";
pub(super) const CONTACT: &str = "kithrail/contract-pair/v2";
pub(super) const CONSENT: &str = "kithrail/verified-contract-consent/v1";

fn commitment(s: &str) -> bool {
    valid_hash(s) && s.bytes().any(|b| b != b'0')
}

impl ContractProfile {
    pub(super) fn pin(&self) -> Result<Id> {
        network(self.chain_id)?;
        kithrail_identity::check_operator_key(&self.verifier)?;
        ensure!(
            public_address(&self.address)? == self.address
                && commitment(&self.network)
                && commitment(&self.code_hash)
                && self.code_hash != hex::encode(Keccak256::digest([])),
            "invalid contract wallet profile"
        );
        Ok(digest(&(PROFILE, self)))
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    pub version: u16,
    pub chain_id: u64,
    pub device: String,
    pub address: String,
    pub nonce: String,
    pub issued_at: u64,
    pub expires_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<ContractProfile>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub challenge: Signed<Challenge>,
    pub wallet_signature: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_consent: Option<Signed<ContractConsent>>,
}

pub(crate) fn network(chain_id: u64) -> Result<()> {
    ensure!(
        chain_id >> 24 == 0x4b4954 && chain_id & 0xffffff != 0,
        "choose a Kithrail private testnet chain ID"
    );
    Ok(())
}

fn public_address(s: &str) -> Result<String> {
    let raw = s
        .strip_prefix("0x")
        .context("provide a public 0x address")?;
    ensure!(
        raw.len() == 40
            && raw.bytes().all(|c| c.is_ascii_hexdigit())
            && raw.bytes().any(|c| c != b'0'),
        "provide a nonzero 20-byte public address"
    );
    let normal = raw.to_ascii_lowercase();
    if raw != normal {
        // EIP-55. Check the original case before converting to the wire form.
        let hash = Keccak256::digest(normal.as_bytes());
        for (i, c) in raw
            .bytes()
            .enumerate()
            .filter(|(_, c)| c.is_ascii_alphabetic())
        {
            let mask = if i % 2 == 0 { 0x80 } else { 0x08 };
            ensure!(
                c.is_ascii_uppercase() == (hash[i / 2] & mask != 0),
                "invalid address checksum"
            );
        }
    }
    Ok(format!("0x{normal}"))
}

impl Challenge {
    pub(super) fn create(
        device: &Identity,
        chain_id: u64,
        address: &str,
        at: u64,
    ) -> Result<Signed<Self>> {
        network(chain_id)?;
        let challenge = Self {
            version: 1,
            chain_id,
            address: public_address(address)?,
            device: device.id(),
            nonce: hex::encode(kithrail_identity::random_key()),
            issued_at: at,
            expires_at: at.checked_add(LIFETIME).context("invalid clock")?,
            contract: None,
        };
        Ok(device.sign(DOMAIN, challenge))
    }

    pub(super) fn contract(
        device: &Identity,
        profile: ContractProfile,
        expected: &str,
        at: u64,
    ) -> Result<Signed<Self>> {
        ensure!(
            profile.pin()? == expected,
            "compare the private contract verifier pin independently"
        );
        let request = Self {
            version: 2,
            chain_id: profile.chain_id,
            address: profile.address.clone(),
            device: device.id(),
            nonce: hex::encode(kithrail_identity::random_key()),
            issued_at: at,
            expires_at: at.checked_add(LIFETIME).context("invalid clock")?,
            contract: Some(profile),
        };
        Ok(device.sign(CONTACT, request))
    }

    fn message(&self) -> String {
        format!(
            "Kithrail private testnet reward pairing v1\nDevice: {}\nChain ID: {}\nBeneficiary: {}\nNonce: {}\nIssued: {}\nExpires: {}\nNo transfer, spending or signing permission.",
            self.device, self.chain_id, self.address, self.nonce, self.issued_at, self.expires_at
        )
    }

    pub(super) fn signing_hash(&self) -> [u8; 32] {
        let message = self.message();
        Keccak256::new()
            .chain_update(format!("\x19Ethereum Signed Message:\n{}", message.len()))
            .chain_update(message.as_bytes())
            .finalize()
            .into()
    }
}

impl Response {
    pub(super) fn verify(&self, expected: &Signed<Challenge>, device: &str, at: u64) -> Result<()> {
        let c = &self.challenge.value;
        network(c.chain_id)?;
        ensure!(
            self.challenge.hash() == expected.hash()
                && c.device == device
                && matches!((c.version, &c.contract), (1, None) | (2, Some(_)))
                && c.issued_at > 0
                && c.issued_at <= at
                && c.expires_at > at
                && c.expires_at.checked_sub(c.issued_at) == Some(LIFETIME)
                && valid_hash(&c.nonce)
                && c.nonce.bytes().any(|b| b != b'0')
                && public_address(&c.address)? == c.address,
            "pairing does not match the current challenge or has expired"
        );
        if let Some(profile) = &c.contract {
            // The challenge was created from a separate, owner-pinned verifier
            // profile. Do not accept a replacement verifier from this reply.
            self.challenge.verify(CONTACT, device)?;
            profile.pin()?;
            ensure!(
                profile.address == c.address
                    && profile.chain_id == c.chain_id
                    && self.wallet_signature.is_empty(),
                "unexpected contract association"
            );
            let consent = self
                .contract_consent
                .as_ref()
                .context("contract approval required")?;
            consent.verify(CONSENT, &profile.verifier)?;
            let approval = &consent.value;
            ensure!(
                approval.challenge == expected.hash()
                    && approval.observed_at >= c.issued_at
                    && approval.observed_at <= at
                    && approval.height > 0
                    && commitment(&approval.block)
                    && commitment(&approval.state_root)
                    && commitment(&approval.signature_commitment),
                "verifier did not confirm this wallet on a current block"
            );
            return Ok(());
        }
        ensure!(
            self.contract_consent.is_none(),
            "unexpected contract approval"
        );
        self.challenge.verify(DOMAIN, device)?;
        let data = self
            .wallet_signature
            .strip_prefix("0x")
            .context("expected a wallet signature")?;
        ensure!(
            data.len() == 130
                && data
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid wallet signature"
        );
        let bytes = hex::decode(data)?;
        let signature = Signature::from_slice(&bytes[..64])?;
        ensure!(
            signature.normalize_s() == signature && matches!(bytes[64], 27 | 28),
            "noncanonical wallet signature"
        );
        let key = VerifyingKey::recover_from_prehash(
            &c.signing_hash(),
            &signature,
            RecoveryId::try_from(bytes[64] - 27)?,
        )
        .context("invalid wallet signature")?;
        let encoded = key.to_sec1_point(false);
        let hash = Keccak256::digest(&encoded.as_bytes()[1..]);
        ensure!(
            hex::encode(&hash[12..]) == c.address[2..],
            "wallet signer does not match the approved address"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_wire_format_and_network_scope() -> Result<()> {
        let address = "0x52908400098527886E0F7030069857D2E4169EE7";
        assert_eq!(public_address(address)?, address.to_lowercase());
        assert!(public_address("0x52908400098527886e0F7030069857D2E4169EE7").is_err());
        assert!(public_address("0x0000000000000000000000000000000000000000").is_err());
        for id in [
            0,
            1,
            1337,
            0x4b4953000000,
            0x4b4954000000,
            0x4b4955000000,
            u64::MAX,
        ] {
            assert!(network(id).is_err());
        }
        network(0x4b4954480001)?;
        Ok(())
    }
}
