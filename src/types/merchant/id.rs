use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MerchantId(pub String);

pub fn to_merchant_id(id: String) -> MerchantId {
    MerchantId(id)
}

pub fn merchant_id_to_text(id: MerchantId) -> String {
    id.0
}

pub fn to_optional_merchant_id(id: Option<String>) -> Option<MerchantId> {
    id.map(to_merchant_id)
}

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize, Copy)]
pub struct MerchantPId(pub i64);

pub fn to_merchant_pid(id: i64) -> MerchantPId {
    MerchantPId(id)
}

pub fn merchant_pid_to_text(id: MerchantPId) -> i64 {
    id.0
}

/// Longest merchant id a creation path accepts, the length Hyperswitch allows.
pub const MERCHANT_ID_MAX_LEN: usize = 64;

/// Whether a new merchant id is safe to embed in Redis keys and glob patterns.
/// Only ASCII letters, digits, `_` and `-`, up to [`MERCHANT_ID_MAX_LEN`] characters.
pub fn is_valid_merchant_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MERCHANT_ID_MAX_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_generated_and_hyperswitch_ids() {
        assert!(is_valid_merchant_id("merchant_0123456789ab"));
        assert!(is_valid_merchant_id("pro_AbC123xyz-9"));
        assert!(is_valid_merchant_id(&"a".repeat(MERCHANT_ID_MAX_LEN)));
    }

    #[test]
    fn rejects_glob_metacharacters_and_bad_lengths() {
        for id in [
            "", "*", "acme*", "ac?me", "[a]", "a\\b", "a b", "a.b", "a:b", "a{b}",
        ] {
            assert!(!is_valid_merchant_id(id), "{id:?} should be rejected");
        }
        assert!(!is_valid_merchant_id(&"a".repeat(MERCHANT_ID_MAX_LEN + 1)));
    }
}
