//! Authenticated encryption at rest for tenant-managed secrets (e.g. SSO client
//! secrets) using AES-256-GCM with domain-bound AAD.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use rand::rngs::OsRng;
use rand::RngCore;

use crate::error::{ApiError, ApiResult};

/// 32-byte AES-256-GCM cipher configured from `QMS_SECRET_ENCRYPTION_KEY`.
#[derive(Clone)]
pub struct SecretCipher {
    key: [u8; 32],
}

impl std::fmt::Debug for SecretCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretCipher([REDACTED])")
    }
}

impl SecretCipher {
    pub fn from_base64(encoded: &str) -> Result<Self, String> {
        let raw = STANDARD
            .decode(encoded.trim())
            .map_err(|_| "QMS_SECRET_ENCRYPTION_KEY must be valid base64".to_string())?;
        let key: [u8; 32] = raw
            .try_into()
            .map_err(|_| "QMS_SECRET_ENCRYPTION_KEY must decode to exactly 32 bytes".to_string())?;
        Ok(Self { key })
    }

    pub fn from_raw_key(key: [u8; 32]) -> Self {
        Self { key }
    }

    pub fn encrypt(&self, aad: &[u8], plaintext: &[u8]) -> ApiResult<(Vec<u8>, Vec<u8>)> {
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| ApiError::internal("failed to initialize secret cipher"))?;
        let mut nonce_bytes = [0u8; 12];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| ApiError::internal("failed to encrypt secret"))?;
        Ok((ciphertext, nonce_bytes.to_vec()))
    }

    pub fn decrypt(&self, aad: &[u8], ciphertext: &[u8], nonce_bytes: &[u8]) -> ApiResult<Vec<u8>> {
        if nonce_bytes.len() != 12 {
            return Err(ApiError::internal("stored secret nonce has invalid length"));
        }
        let cipher = Aes256Gcm::new_from_slice(&self.key)
            .map_err(|_| ApiError::internal("failed to initialize secret cipher"))?;
        let nonce = Nonce::from_slice(nonce_bytes);
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| {
                ApiError::internal(
                    "failed to decrypt stored secret; check QMS_SECRET_ENCRYPTION_KEY",
                )
            })
    }
}

/// Builds the domain-separated AAD binding a secret to one tenant and provider.
pub fn sso_secret_aad(tenant_id: uuid::Uuid, provider: &str) -> Vec<u8> {
    format!("omni-qms:sso:{tenant_id}:{provider}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_encrypt_decrypt_and_reject_wrong_aad() {
        let key = STANDARD.encode([7u8; 32]);
        let cipher = SecretCipher::from_base64(&key).unwrap();
        let aad = sso_secret_aad(uuid::Uuid::nil(), "DINGTALK");
        let (ct, nonce) = cipher.encrypt(&aad, b"super-secret-value").unwrap();
        assert_ne!(ct, b"super-secret-value");

        let pt = cipher.decrypt(&aad, &ct, &nonce).unwrap();
        assert_eq!(pt, b"super-secret-value");

        let wrong_aad = sso_secret_aad(uuid::Uuid::nil(), "FEISHU");
        assert!(cipher.decrypt(&wrong_aad, &ct, &nonce).is_err());
    }

    #[test]
    fn rejects_invalid_key_length() {
        let short = STANDARD.encode([1u8; 16]);
        assert!(SecretCipher::from_base64(&short).is_err());
    }
}
