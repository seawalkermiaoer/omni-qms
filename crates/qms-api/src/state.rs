//! Shared application state.

use std::sync::Arc;

use sqlx::PgPool;

use crate::config::AppConfig;
use crate::crypto::SecretCipher;
use crate::error::{ApiError, ApiResult};
use crate::sso::client::{ReqwestSsoClient, SsoHttpClient};
use crate::sso::wecom::WeComTokenCache;
use crate::storage::{build_backend, ObjectBackend};

/// Everything the router needs.
#[derive(Clone)]
pub struct AppState {
    config: Arc<AppConfig>,
    pool: PgPool,
    objects: Arc<dyn ObjectBackend>,
    sso_http: Arc<dyn SsoHttpClient>,
    secret_cipher: Option<SecretCipher>,
    wecom_token_cache: Arc<WeComTokenCache>,
}

impl AppState {
    pub fn new(config: AppConfig, pool: PgPool) -> Self {
        let objects = build_backend(&config.object_store)
            .expect("object store backend must be buildable from validated configuration");
        let secret_cipher = config
            .secret_encryption_key
            .as_deref()
            .and_then(|raw| SecretCipher::from_base64(raw).ok());
        Self {
            config: Arc::new(config),
            pool,
            objects,
            sso_http: Arc::new(ReqwestSsoClient::new()),
            secret_cipher,
            wecom_token_cache: Arc::new(WeComTokenCache::default()),
        }
    }

    pub fn with_sso_http(mut self, client: Arc<dyn SsoHttpClient>) -> Self {
        self.sso_http = client;
        self
    }

    pub fn with_secret_cipher(mut self, cipher: SecretCipher) -> Self {
        self.secret_cipher = Some(cipher);
        self
    }

    pub fn config(&self) -> &AppConfig {
        &self.config
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The content-addressed object store that holds attachment bytes.
    pub fn objects(&self) -> &Arc<dyn ObjectBackend> {
        &self.objects
    }

    pub fn sso_http(&self) -> &Arc<dyn SsoHttpClient> {
        &self.sso_http
    }

    pub fn secret_cipher(&self) -> Option<&SecretCipher> {
        self.secret_cipher.as_ref()
    }

    pub fn require_secret_cipher(&self) -> ApiResult<&SecretCipher> {
        self.secret_cipher.as_ref().ok_or_else(|| {
            ApiError::precondition_required(
                "SECRET_ENCRYPTION_KEY_MISSING",
                "QMS_SECRET_ENCRYPTION_KEY must be configured on the server before managing or using SSO secrets",
            )
        })
    }

    pub fn wecom_token_cache(&self) -> &Arc<WeComTokenCache> {
        &self.wecom_token_cache
    }
}
