//! Deterministic canonical JSON and SM3 digests.
//!
//! The canonical form is what makes hashes reproducible between the Rust
//! process and the JSONB round-trip in PostgreSQL:
//!   * object keys are sorted byte-wise,
//!   * no insignificant whitespace is emitted,
//!   * floating point numbers are rejected, because `jsonb` does not preserve
//!     the exact textual form of a float and a silent round-trip difference
//!     would break every digest that depends on it.

use serde_json::Value;
use sm3::{Digest, Sm3};

/// Errors produced while canonicalising a JSON value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanonicalError {
    /// A floating point number was found. Floats are rejected on purpose.
    FloatNotSupported { path: String },
    /// A number could not be rendered deterministically.
    UnsupportedNumber { path: String },
}

impl std::fmt::Display for CanonicalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CanonicalError::FloatNotSupported { path } => {
                write!(f, "floating point value is not canonicalisable at {path}")
            }
            CanonicalError::UnsupportedNumber { path } => {
                write!(f, "unsupported number representation at {path}")
            }
        }
    }
}

impl std::error::Error for CanonicalError {}

/// Lower-case hex encoding.
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// SM3 digest of `bytes`, lower-case hex (64 characters).
pub fn sm3_hex(bytes: &[u8]) -> String {
    let mut hasher = Sm3::new();
    hasher.update(bytes);
    to_hex(&hasher.finalize())
}

/// Canonical JSON rendering of `value`.
pub fn canonicalize(value: &Value) -> Result<String, CanonicalError> {
    let mut out = String::new();
    write_canonical(value, &mut out, "$")?;
    Ok(out)
}

/// SM3 digest of the canonical JSON rendering of `value`.
pub fn digest_value(value: &Value) -> Result<String, CanonicalError> {
    Ok(sm3_hex(canonicalize(value)?.as_bytes()))
}

fn write_canonical(value: &Value, out: &mut String, path: &str) -> Result<(), CanonicalError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if number.is_i64() || number.is_u64() {
                out.push_str(&number.to_string());
            } else if number.is_f64() {
                return Err(CanonicalError::FloatNotSupported {
                    path: path.to_string(),
                });
            } else {
                return Err(CanonicalError::UnsupportedNumber {
                    path: path.to_string(),
                });
            }
        }
        Value::String(text) => {
            out.push_str(&serde_json::to_string(text).expect("string serialization cannot fail"));
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out, &format!("{path}[{index}]"))?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).expect("key serialization cannot fail"));
                out.push(':');
                write_canonical(&map[*key], out, &format!("{path}.{key}"))?;
            }
            out.push('}');
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sm3_matches_the_published_test_vector() {
        assert_eq!(
            sm3_hex(b"abc"),
            "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
        );
    }

    #[test]
    fn keys_are_sorted() {
        assert_eq!(
            canonicalize(&json!({"b": 2, "a": 1})).unwrap(),
            "{\"a\":1,\"b\":2}"
        );
    }

    #[test]
    fn floats_are_rejected() {
        assert!(canonicalize(&json!({"x": 1.5})).is_err());
    }
}
