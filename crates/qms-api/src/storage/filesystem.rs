//! Local filesystem backend: the development and test object store.
//!
//! Objects live at `<root>/<tenant_id>/<sm3_hex>`. The same bytes stored twice
//! are a no-op; different bytes under an existing digest are refused so evidence
//! can never be replaced.

use std::path::PathBuf;

use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::storage::{validate_digest, ObjectBackend};

/// A tenant- and digest-addressed object store rooted at one directory.
#[derive(Clone, Debug)]
pub struct FilesystemBackend {
    root: PathBuf,
}

impl FilesystemBackend {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn object_path(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<PathBuf> {
        validate_digest(content_hash)?;
        Ok(self.root.join(tenant_id.to_string()).join(content_hash))
    }
}

#[async_trait::async_trait]
impl ObjectBackend for FilesystemBackend {
    async fn put(&self, tenant_id: Uuid, content_hash: &str, bytes: &[u8]) -> ApiResult<()> {
        let path = self.object_path(tenant_id, content_hash)?;
        if tokio::fs::try_exists(&path)
            .await
            .map_err(|e| ApiError::internal(format!("object store is unreadable: {e}")))?
        {
            let stored = tokio::fs::read(&path).await.map_err(|e| {
                ApiError::internal(format!("stored attachment content is unreadable: {e}"))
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
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                ApiError::internal(format!("object store directory is not writable: {e}"))
            })?;
        }
        tokio::fs::write(&path, bytes)
            .await
            .map_err(|e| ApiError::internal(format!("attachment content could not be stored: {e}")))
    }

    async fn get(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<Vec<u8>> {
        let path = self.object_path(tenant_id, content_hash)?;
        tokio::fs::read(&path).await.map_err(|_| {
            ApiError::not_found(
                "ATTACHMENT_CONTENT_MISSING",
                "the stored attachment content is missing",
            )
        })
    }

    async fn exists(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<bool> {
        let path = self.object_path(tenant_id, content_hash)?;
        tokio::fs::try_exists(&path)
            .await
            .map_err(|e| ApiError::internal(format!("object store is unreadable: {e}")))
    }

    async fn list(&self) -> ApiResult<Vec<(Uuid, String)>> {
        let mut objects = Vec::new();
        if !tokio::fs::try_exists(&self.root)
            .await
            .map_err(|e| ApiError::internal(format!("object store is unreadable: {e}")))?
        {
            return Ok(objects);
        }
        let mut tenants = tokio::fs::read_dir(&self.root)
            .await
            .map_err(|e| ApiError::internal(format!("read object store: {e}")))?;
        while let Some(tenant) = tenants
            .next_entry()
            .await
            .map_err(|e| ApiError::internal(format!("read object store entry: {e}")))?
        {
            if !tenant
                .file_type()
                .await
                .map_err(|e| ApiError::internal(format!("read object store entry type: {e}")))?
                .is_dir()
            {
                continue;
            }
            let tenant_name = tenant.file_name().to_string_lossy().to_string();
            let Ok(tenant_id) = Uuid::parse_str(&tenant_name) else {
                continue;
            };
            let mut entries = tokio::fs::read_dir(tenant.path())
                .await
                .map_err(|e| ApiError::internal(format!("read tenant objects: {e}")))?;
            while let Some(entry) = entries
                .next_entry()
                .await
                .map_err(|e| ApiError::internal(format!("read tenant object: {e}")))?
            {
                if !entry
                    .file_type()
                    .await
                    .map_err(|e| ApiError::internal(format!("read object type: {e}")))?
                    .is_file()
                {
                    continue;
                }
                let content_hash = entry.file_name().to_string_lossy().to_string();
                if validate_digest(&content_hash).is_ok() {
                    objects.push((tenant_id, content_hash));
                }
            }
        }
        objects.sort();
        Ok(objects)
    }
}
