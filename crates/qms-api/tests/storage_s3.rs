//! Env-gated contract test for the S3-compatible backend (RustFS / Aliyun OSS /
//! Tencent COS). It only runs when a real endpoint and credentials are provided
//! through the environment; otherwise it skips so the default suite stays green
//! without Docker or cloud access.
//!
//! Required env: QMS_S3_TEST_ENDPOINT, QMS_S3_TEST_REGION, QMS_S3_TEST_BUCKET,
//! QMS_S3_TEST_ACCESS_KEY_ID, QMS_S3_TEST_SECRET_ACCESS_KEY.
//! Optional: QMS_S3_TEST_PATH_STYLE, QMS_S3_TEST_DISABLE_CHUNKED.
//!
//! Use a dedicated test bucket: the backend exposes no delete, so each run
//! writes fresh digest-addressed objects and leaves them behind.
#![cfg(feature = "s3")]

use qms_api::config::S3Config;
use qms_api::storage::s3::S3Backend;
use qms_api::storage::ObjectBackend;
use uuid::Uuid;

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn test_config() -> Option<S3Config> {
    Some(S3Config {
        endpoint: env("QMS_S3_TEST_ENDPOINT")?,
        region: env("QMS_S3_TEST_REGION")?,
        bucket: env("QMS_S3_TEST_BUCKET")?,
        access_key_id: env("QMS_S3_TEST_ACCESS_KEY_ID")?,
        secret_access_key: env("QMS_S3_TEST_SECRET_ACCESS_KEY")?,
        path_style: env("QMS_S3_TEST_PATH_STYLE")
            .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
            .unwrap_or(false),
        disable_chunked: env("QMS_S3_TEST_DISABLE_CHUNKED")
            .map(|v| matches!(v.as_str(), "1" | "true" | "yes" | "on"))
            .unwrap_or(false),
        object_lock: false,
    })
}

/// A fresh, valid 64-hex digest so repeated runs never collide.
fn fresh_digest() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

#[tokio::test]
async fn s3_backend_roundtrip_and_immutability() {
    let Some(cfg) = test_config() else {
        eprintln!("skipping S3 contract test: no QMS_S3_TEST_* endpoint configured");
        return;
    };
    let backend = S3Backend::new(&cfg);
    let tenant = Uuid::new_v4();
    let digest = fresh_digest();

    assert!(!backend.exists(tenant, &digest).await.unwrap());
    backend.put(tenant, &digest, b"evidence").await.unwrap();
    assert!(backend.exists(tenant, &digest).await.unwrap());
    assert_eq!(backend.get(tenant, &digest).await.unwrap(), b"evidence");

    // Same bytes again is a no-op.
    backend.put(tenant, &digest, b"evidence").await.unwrap();

    // Different bytes under the same digest are refused.
    let err = backend.put(tenant, &digest, b"tampered").await.unwrap_err();
    assert_eq!(err.code, "ATTACHMENT_CONTENT_IMMUTABLE");
    assert_eq!(backend.get(tenant, &digest).await.unwrap(), b"evidence");

    // The object appears in the tenant's listing.
    let listed = backend.list().await.unwrap();
    assert!(listed.contains(&(tenant, digest.clone())));
}
