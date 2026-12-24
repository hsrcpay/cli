//! The signature headers of a delivery, as the platform makes them. Pure.

use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign};

use crate::secret::Secret;

pub const HEADER: &str = "Hsrcpay-Signature";
/// The body alone, without a time: receivers that have not moved still read it.
pub const LEGACY_HEADER: &str = "X-Hsrcpay-Signature";

/// `t=<unix seconds>,v1=<hex HMAC-SHA256(secret, "<t>.<body>")>`.
pub fn header(secret: &Secret, body: &str, unix_seconds: u64) -> String {
    format!("t={unix_seconds},v1={}", hex_hmac(secret, &format!("{unix_seconds}.{body}")))
}

pub fn legacy_header(secret: &Secret, body: &str) -> String {
    format!("sha256={}", hex_hmac(secret, body))
}

fn hex_hmac(secret: &Secret, text: &str) -> String {
    let key = Key::new(HMAC_SHA256, secret.expose().as_bytes());
    sign(&key, text.as_bytes()).as_ref().iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The expected values were computed with Python's `hmac` module.
    #[test]
    fn matches_a_fixed_vector() {
        let secret = Secret::new("whsec_example");
        let body = r#"{"id":"evt_example","amount":5,"name":"é"}"#;
        let v1 = "7d3a6364d8082c14123cdbabe4a70ea2c7a9aaf0af60b89c5073a271bbcc27ec";
        assert_eq!(header(&secret, body, 1_767_225_600), format!("t=1767225600,v1={v1}"));
        let legacy = "45ea751972efc5bd6e45f9bc8aa3eb3dddfa024d05362ec1993dc62acfad6791";
        assert_eq!(legacy_header(&secret, body), format!("sha256={legacy}"));
    }
}
