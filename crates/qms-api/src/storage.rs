//! The content-addressed object store that holds attachment bytes.
//!
//! Final plan section 12: the first-year hosted form is a Rust service plus
//! PostgreSQL plus object storage. This is the local, filesystem-backed
//! implementation of that object storage: objects are addressed by tenant and
//! SM3 digest, so the same bytes are stored once and a stored object can never
//! be addressed by anything but the digest that was recorded with the evidence.

use std::path::PathBuf;

use uuid::Uuid;

use crate::error::{ApiError, ApiResult};

/// A tenant- and digest-addressed object store rooted at one directory.
#[derive(Clone, Debug)]
pub struct ObjectStore {
    root: PathBuf,
}

impl ObjectStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn object_path(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<PathBuf> {
        if content_hash.len() != 64 || !content_hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ApiError::internal(
                "refusing to address an object with a malformed digest",
            ));
        }
        Ok(self.root.join(tenant_id.to_string()).join(content_hash))
    }

    /// Stores the bytes under their digest. Storing the same bytes twice is a
    /// no-op, so a retried capture never duplicates evidence, and stored bytes
    /// can never be replaced: evidence is preserved, not overwritten.
    pub fn put(&self, tenant_id: Uuid, content_hash: &str, bytes: &[u8]) -> ApiResult<()> {
        let path = self.object_path(tenant_id, content_hash)?;
        if path.exists() {
            let stored = std::fs::read(&path).map_err(|error| {
                ApiError::internal(format!("stored attachment content is unreadable: {error}"))
            })?;
            if stored != bytes {
                return Err(ApiError::conflict(
                    "ATTACHMENT_CONTENT_IMMUTABLE",
                    "stored evidence may never be replaced",
                ));
            }
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| {
                ApiError::internal(format!("object store directory is not writable: {error}"))
            })?;
        }
        std::fs::write(&path, bytes).map_err(|error| {
            ApiError::internal(format!("attachment content could not be stored: {error}"))
        })
    }

    /// Reads the stored bytes. The caller must still verify them against the
    /// recorded digest.
    pub fn get(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<Vec<u8>> {
        let path = self.object_path(tenant_id, content_hash)?;
        std::fs::read(&path).map_err(|_| {
            ApiError::not_found(
                "ATTACHMENT_CONTENT_MISSING",
                "the stored attachment content is missing",
            )
        })
    }
}
