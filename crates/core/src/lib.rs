//! Portable organization records and deterministic state transitions.
//! No network, model or host privileges live in this crate.
mod attestation;
mod contributions;
pub use attestation::*;
pub use contributions::*;
mod domain;
mod findings;
pub use findings::*;
mod trials;
pub use trials::*;
mod goals;
pub use goals::*;
mod intake;
pub use intake::*;
mod renewals;
pub use renewals::*;
mod licenses;
mod projection;
pub use domain::*;
pub use licenses::*;
pub use projection::*;

use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Protocol v1 uses integer fields, structs in declared field order and sorted maps.
pub fn digest<T: Serialize + ?Sized>(what: &T) -> String {
    blake3::hash(&serde_json::to_vec(what).expect("protocol values are serializable"))
        .to_hex()
        .to_string()
}

pub fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && s != "."
        && s != ".."
}

/// A minimum content check, independent of model-side JSON conformance.
/// The actual merits of a proposal still require validation and review.
pub fn substantive(text: &str) -> bool {
    let mut chars = text.chars().filter(|c| c.is_alphanumeric());
    let Some(first) = chars.next() else {
        return false;
    };
    let mut varied = false;
    let mut count = 1;
    for ch in chars {
        varied |= ch != first;
        count += 1;
        if varied && count >= 8 {
            return true;
        }
    }
    false
}
#[cfg(test)]
mod tests {
    #[test]
    fn punctuation_is_not_a_result() {
        for invalid in ["", "} {", "{} . . !!!??", "aaaaaaaaaaa"] {
            assert!(!super::substantive(invalid));
        }
        assert!(super::substantive("急行列車の停車駅を定義する"));
    }
}
