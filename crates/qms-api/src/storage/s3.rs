//! S3-compatible backend: RustFS, Aliyun OSS and Tencent COS.
//!
//! All three speak the S3 API, so one client covers them — only the endpoint,
//! region and addressing style differ (see `S3Config`). The key is the same
//! `<tenant>/<sm3>` used by the filesystem backend. SM3 is computed and verified
//! by the API layer; the backend stores bytes and never trusts an ETag as a digest.
//!
//! Immutability is enforced two ways: a HEAD-then-compare guard, and a conditional
//! `If-None-Match: *` write so a concurrent capture can never overwrite evidence.

use aws_config::{BehaviorVersion, Region, SdkConfig};
use aws_credential_types::provider::SharedCredentialsProvider;
use aws_credential_types::Credentials;
use aws_sdk_s3::config::{
    Builder as S3ConfigBuilder, RequestChecksumCalculation, ResponseChecksumValidation,
};
use aws_sdk_s3::error::ProvideErrorMetadata;
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::types::ObjectLockLegalHoldStatus;
use aws_sdk_s3::Client;
use uuid::Uuid;

use crate::config::S3Config;
use crate::error::{ApiError, ApiResult};
use crate::storage::{object_key, validate_digest, ObjectBackend};

/// An S3-compatible object store addressed by tenant and SM3 digest.
#[derive(Clone, Debug)]
pub struct S3Backend {
    client: Client,
    bucket: String,
    object_lock: bool,
}

impl S3Backend {
    pub fn new(cfg: &S3Config) -> Self {
        let credentials = Credentials::new(
            &cfg.access_key_id,
            &cfg.secret_access_key,
            None,
            None,
            "qms-object-store",
        );
        let sdk = SdkConfig::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(cfg.region.clone()))
            .credentials_provider(SharedCredentialsProvider::new(credentials))
            .endpoint_url(cfg.endpoint.clone())
            .build();
        let mut builder = S3ConfigBuilder::from(&sdk).force_path_style(cfg.path_style);
        if cfg.disable_chunked {
            // Aliyun OSS rejects aws-chunked transfer encoding; ask the SDK to
            // send a plain payload with a computed checksum instead of a trailer.
            builder = builder
                .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
                .response_checksum_validation(ResponseChecksumValidation::WhenRequired);
        }
        Self {
            client: Client::from_conf(builder.build()),
            bucket: cfg.bucket.clone(),
            object_lock: cfg.object_lock,
        }
    }
}

/// Maps any S3 SDK error to the platform envelope without leaking credentials.
fn map_error<E: ProvideErrorMetadata + std::fmt::Debug>(
    error: aws_sdk_s3::error::SdkError<E>,
) -> ApiError {
    match error.code() {
        Some("NoSuchKey") | Some("NotFound") => ApiError::not_found(
            "ATTACHMENT_CONTENT_MISSING",
            "the stored attachment content is missing",
        ),
        _ => ApiError::internal("the object store request failed"),
    }
}

fn is_not_found<E: ProvideErrorMetadata>(error: &aws_sdk_s3::error::SdkError<E>) -> bool {
    matches!(error.code(), Some("NoSuchKey") | Some("NotFound"))
}

fn is_conditional_conflict<E: ProvideErrorMetadata>(
    error: &aws_sdk_s3::error::SdkError<E>,
) -> bool {
    matches!(
        error.code(),
        Some("PreconditionFailed") | Some("ConditionalRequestConflict")
    )
}

#[async_trait::async_trait]
impl ObjectBackend for S3Backend {
    async fn put(&self, tenant_id: Uuid, content_hash: &str, bytes: &[u8]) -> ApiResult<()> {
        validate_digest(content_hash)?;
        let key = object_key(tenant_id, content_hash);

        if self.exists(tenant_id, content_hash).await? {
            let existing = self.get(tenant_id, content_hash).await?;
            if existing != bytes {
                return Err(ApiError::conflict(
                    "ATTACHMENT_CONTENT_IMMUTABLE",
                    "stored evidence may never be replaced",
                ));
            }
            return Ok(());
        }

        let mut request = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(&key)
            .body(ByteStream::from(bytes.to_vec()))
            .if_none_match("*")
            .metadata("sm3", content_hash);
        if self.object_lock {
            request = request.object_lock_legal_hold_status(ObjectLockLegalHoldStatus::On);
        }

        match request.send().await {
            Ok(_) => Ok(()),
            Err(error) if is_conditional_conflict(&error) => {
                // A concurrent capture won the race; identical bytes are a no-op,
                // different bytes under the same digest are refused.
                let existing = self.get(tenant_id, content_hash).await?;
                if existing == bytes {
                    Ok(())
                } else {
                    Err(ApiError::conflict(
                        "ATTACHMENT_CONTENT_IMMUTABLE",
                        "stored evidence may never be replaced",
                    ))
                }
            }
            Err(error) => Err(map_error(error)),
        }
    }

    async fn get(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<Vec<u8>> {
        validate_digest(content_hash)?;
        let key = object_key(tenant_id, content_hash);
        let response = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(&key)
            .send()
            .await
            .map_err(map_error)?;
        let collected = response
            .body
            .collect()
            .await
            .map_err(|_| ApiError::internal("the object store response could not be read"))?;
        Ok(collected.into_bytes().to_vec())
    }

    async fn exists(&self, tenant_id: Uuid, content_hash: &str) -> ApiResult<bool> {
        validate_digest(content_hash)?;
        let key = object_key(tenant_id, content_hash);
        match self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(&key)
            .send()
            .await
        {
            Ok(_) => Ok(true),
            Err(error) if is_not_found(&error) => Ok(false),
            Err(error) => Err(map_error(error)),
        }
    }

    async fn list(&self) -> ApiResult<Vec<(Uuid, String)>> {
        let mut objects = Vec::new();
        let mut continuation: Option<String> = None;
        loop {
            let response = self
                .client
                .list_objects_v2()
                .bucket(&self.bucket)
                .set_continuation_token(continuation.clone())
                .send()
                .await
                .map_err(map_error)?;
            for object in response.contents() {
                let Some(key) = object.key() else { continue };
                let Some((tenant, hash)) = key.split_once('/') else {
                    continue;
                };
                if let Ok(tenant_id) = Uuid::parse_str(tenant) {
                    if validate_digest(hash).is_ok() {
                        objects.push((tenant_id, hash.to_string()));
                    }
                }
            }
            if response.is_truncated() == Some(true) {
                continuation = response.next_continuation_token().map(str::to_string);
            } else {
                break;
            }
        }
        objects.sort();
        Ok(objects)
    }
}
