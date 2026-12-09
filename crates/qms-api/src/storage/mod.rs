//! The content-addressed object store that holds attachment bytes.
//!
//! Final plan section 12: the first-year hosted form is a Rust service plus
//! PostgreSQL plus object storage. Objects are addressed by tenant and SM3
//! digest, so the same bytes are stored once and a stored object can never be
//! addressed by anything but the digest recorded with the evidence.
//!
//! The backend is pluggable: a local filesystem store for development and a
//! S3-compatible store (RustFS, Aliyun OSS, Tencent COS) for hosted deployments.
//! Every backend keeps the same contract — tenant + SM3 key, immutable bytes,
//! SM3 computed and verified by the API layer, never by the backend.

pub mod filesystem;
#[cfg(feature = "s3")]
pub mod s3;

use std::sync::Arc;

use uuid::Uuid;

use crate::config::ObjectStoreConfig;
use crate::error::{ApiError, ApiResult};

/// Rejects a digest that is not a 64-character hex SM3, shared by every backend
/// so a malformed key can never reach storage.
pub fn validate_digest(content_hash: &str) -> ApiResult<()> {
    if content_hash.len() != 64 || !content_hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ApiError::internal(
            "refusing to address an object with a malformed digest",
        ));
    }
    Ok(())
}

/// The object key shared by every backend: `<tenant_id>/<sm3_hex>`.
pub fn object_key(tenant_id: Uuid, content_hash: &str) -> String {
    format!("{tenant_id}/{content_hash}")
}

/// A tenant- and digest-addressed, immutable object store.
#[async_trait::async_trait]
pub trait ObjectBackend: Send + Sync {
    /// Stores the bytes under their digest. Storing the same bytes twice is a
    /// no-op; storing different bytes under an existing digest is refused, so
    /// evidence is preserved, never overwritten.
    async fn put(&self, tenant_id: Uuid, content_hash: &str, bytes: &[u8]) -> ApiResult<()>;

    /// Reads the stored bytes. The caller still verifies them against the digest.
    async fn get(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<Vec<u8>>;

    /// Whether an object is present, without reading its bytes.
    async fn exists(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<bool>;

    /// Every stored object as `(tenant_id, content_hash)`, sorted. Used by backup.
    async fn list(&self) -> ApiResult<Vec<(Uuid, String)>>;
}

/// Builds the backend selected by configuration. Filesystem is always available;
/// S3 requires the `s3` feature.
pub fn build_backend(config: &ObjectStoreConfig) -> ApiResult<Arc<dyn ObjectBackend>> {
    match config {
        ObjectStoreConfig::Filesystem { root } => {
            Ok(Arc::new(filesystem::FilesystemBackend::new(root.clone())))
        }
        #[cfg(feature = "s3")]
        ObjectStoreConfig::S3(cfg) => Ok(Arc::new(s3::S3Backend::new(cfg))),
        #[cfg(not(feature = "s3"))]
        ObjectStoreConfig::S3(_) => Err(ApiError::internal(
            "the S3 object store backend requires building qms-api with the `s3` feature",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::filesystem::FilesystemBackend;

    const HASH_A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const HASH_B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

    fn tenant(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn temp_root() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("qms-storage-test-{}", Uuid::new_v4().simple()))
    }

    #[test]
    fn digest_must_be_64_hex_chars() {
        assert!(validate_digest(HASH_A).is_ok());
        assert!(validate_digest(&"a".repeat(63)).is_err());
        assert!(validate_digest(&"a".repeat(65)).is_err());
        assert!(validate_digest(&"g".repeat(64)).is_err());
        assert!(validate_digest("").is_err());
    }

    #[test]
    fn key_is_tenant_slash_digest() {
        let t = tenant(0x1111);
        assert_eq!(object_key(t, HASH_A), format!("{t}/{HASH_A}"));
    }

    #[test]
    fn build_backend_filesystem_is_available_without_s3_feature() {
        let cfg = ObjectStoreConfig::Filesystem { root: temp_root() };
        assert!(build_backend(&cfg).is_ok());
    }

    #[tokio::test]
    async fn put_get_roundtrip_and_exists() {
        let root = temp_root();
        let backend = FilesystemBackend::new(root.clone());
        let t = tenant(0x1111);
        assert!(!backend.exists(t, HASH_A).await.unwrap());
        backend.put(t, HASH_A, b"evidence").await.unwrap();
        assert!(backend.exists(t, HASH_A).await.unwrap());
        assert_eq!(backend.get(t, HASH_A).await.unwrap(), b"evidence");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn storing_same_bytes_twice_is_a_noop() {
        let root = temp_root();
        let backend = FilesystemBackend::new(root.clone());
        let t = tenant(0x1111);
        backend.put(t, HASH_A, b"evidence").await.unwrap();
        backend.put(t, HASH_A, b"evidence").await.unwrap();
        assert_eq!(backend.get(t, HASH_A).await.unwrap(), b"evidence");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn different_bytes_under_existing_digest_are_refused() {
        let root = temp_root();
        let backend = FilesystemBackend::new(root.clone());
        let t = tenant(0x1111);
        backend.put(t, HASH_A, b"evidence").await.unwrap();
        let err = backend.put(t, HASH_A, b"tampered").await.unwrap_err();
        assert_eq!(err.code, "ATTACHMENT_CONTENT_IMMUTABLE");
        assert_eq!(backend.get(t, HASH_A).await.unwrap(), b"evidence");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn missing_object_is_not_found() {
        let root = temp_root();
        let backend = FilesystemBackend::new(root.clone());
        let err = backend.get(tenant(0x1111), HASH_A).await.unwrap_err();
        assert_eq!(err.code, "ATTACHMENT_CONTENT_MISSING");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn tenants_are_isolated_by_key() {
        let root = temp_root();
        let backend = FilesystemBackend::new(root.clone());
        let a = tenant(0x1111);
        let b = tenant(0x2222);
        backend.put(a, HASH_A, b"tenant-a").await.unwrap();
        assert!(!backend.exists(b, HASH_A).await.unwrap());
        assert!(backend.get(b, HASH_A).await.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn malformed_digest_never_reaches_storage() {
        let root = temp_root();
        let backend = FilesystemBackend::new(root.clone());
        let t = tenant(0x1111);
        assert!(backend.put(t, "not-a-digest", b"x").await.is_err());
        assert!(backend.get(t, "not-a-digest").await.is_err());
        assert!(backend.exists(t, "not-a-digest").await.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn list_returns_sorted_tenant_digest_pairs() {
        let root = temp_root();
        let backend = FilesystemBackend::new(root.clone());
        let a = tenant(0x2222);
        let b = tenant(0x1111);
        backend.put(a, HASH_B, b"b").await.unwrap();
        backend.put(b, HASH_A, b"a").await.unwrap();
        let listed = backend.list().await.unwrap();
        assert_eq!(
            listed,
            vec![(b, HASH_A.to_string()), (a, HASH_B.to_string())]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn list_on_empty_root_is_empty() {
        let backend = FilesystemBackend::new(temp_root());
        assert!(backend.list().await.unwrap().is_empty());
    }
}
