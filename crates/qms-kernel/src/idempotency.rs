//! Idempotency fingerprinting.
//!
//! The fingerprint binds the HTTP method, the request path and the exact
//! request body bytes to the idempotency key, so replaying the same key with a
//! different payload is detectable.

use crate::canonical::sm3_hex;

/// Computes the idempotency fingerprint for a request.
pub fn fingerprint(method: &str, path: &str, body: &[u8]) -> String {
    let mut buffer = Vec::with_capacity(method.len() + path.len() + body.len() + 2);
    buffer.extend_from_slice(method.as_bytes());
    buffer.push(b'\n');
    buffer.extend_from_slice(path.as_bytes());
    buffer.push(b'\n');
    buffer.extend_from_slice(body);
    sm3_hex(&buffer)
}
