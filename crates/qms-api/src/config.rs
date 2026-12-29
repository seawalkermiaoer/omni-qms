//! Runtime configuration.
//!
//! Final plan section 5: agent and source-system tokens come from the
//! environment and map to fixed server-side actors. Seeded demo credentials and
//! tokens are refused in production mode; they are never embedded as
//! production defaults.

use std::fmt;

use uuid::Uuid;

/// The deployment mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppEnv {
    Development,
    Test,
    Production,
}

impl AppEnv {
    pub fn as_str(self) -> &'static str {
        match self {
            AppEnv::Development => "development",
            AppEnv::Test => "test",
            AppEnv::Production => "production",
        }
    }

    pub fn parse(value: &str) -> Option<AppEnv> {
        match value.trim().to_ascii_lowercase().as_str() {
            "development" | "dev" => Some(AppEnv::Development),
            "test" | "testing" => Some(AppEnv::Test),
            "production" | "prod" => Some(AppEnv::Production),
            _ => None,
        }
    }
}

impl fmt::Display for AppEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why configuration could not be read.
#[derive(Debug)]
pub enum ConfigError {
    Missing(String),
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Missing(name) => write!(f, "environment variable {name} is required"),
            ConfigError::Invalid(name) => write!(f, "environment variable {name} is invalid"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// The full runtime configuration.
#[derive(Clone, Debug)]
pub struct AppConfig {
    pub env: AppEnv,
    pub database_url: String,
    pub agent_token: Option<String>,
    pub agent_actor_id: Option<Uuid>,
    pub agent_tenant_id: Option<Uuid>,
    pub source_token: Option<String>,
    pub source_actor_id: Option<Uuid>,
    pub source_tenant_id: Option<Uuid>,
    /// A second source-system identity, so that a connector only ever reaches
    /// the systems it is bound to.
    pub source_b_token: Option<String>,
    pub source_b_actor_id: Option<Uuid>,
    pub source_b_tenant_id: Option<Uuid>,
    pub session_ttl_seconds: i64,
    /// Whether the seeded demo actors and tokens may be used at all.
    pub allow_seeded_demo: bool,
    /// Publicly reachable origin used to construct OAuth2/SSO callback URLs.
    pub public_base_url: String,
    /// Optional pinned tenant for single-tenant standalone deployments.
    pub default_tenant_id: Option<Uuid>,
    /// Base64-encoded 32-byte key for encrypting SSO client secrets at rest.
    pub secret_encryption_key: Option<String>,
    /// The content-addressed object store that holds attachment bytes.
    pub object_store: ObjectStoreConfig,
}

/// Which object store backend holds attachment bytes, and how to reach it.
#[derive(Clone, Debug)]
pub enum ObjectStoreConfig {
    /// Local filesystem store rooted at one directory (development and test).
    Filesystem { root: std::path::PathBuf },
    /// S3-compatible store: RustFS, Aliyun OSS or Tencent COS, selected by endpoint.
    S3(S3Config),
}

/// Connection settings for an S3-compatible object store. The same fields drive
/// RustFS (path-style), Aliyun OSS and Tencent COS (virtual-hosted style).
#[derive(Clone, Debug)]
pub struct S3Config {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
    /// RustFS/MinIO need path-style; Aliyun OSS and Tencent COS use virtual-hosted.
    pub path_style: bool,
    /// Aliyun OSS rejects aws-chunked transfer encoding; disable it there.
    pub disable_chunked: bool,
    /// Optional server-side WORM (S3 Object Lock / compliance retention).
    pub object_lock: bool,
}

impl ObjectStoreConfig {
    /// Reads the backend selection from the environment. Defaults to filesystem
    /// so existing development and test setups are unchanged.
    pub fn from_env() -> Result<Self, ConfigError> {
        let backend = env_string("QMS_OBJECT_STORE_BACKEND")
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_else(|| "filesystem".to_string());
        match backend.as_str() {
            "filesystem" | "fs" | "local" => Ok(ObjectStoreConfig::Filesystem {
                root: default_object_store_root(),
            }),
            "s3" => Ok(ObjectStoreConfig::S3(S3Config::from_env()?)),
            other => Err(ConfigError::Invalid(format!(
                "QMS_OBJECT_STORE_BACKEND (unknown backend {other})"
            ))),
        }
    }
}

impl S3Config {
    fn from_env() -> Result<Self, ConfigError> {
        let require =
            |name: &str| env_string(name).ok_or_else(|| ConfigError::Missing(name.to_string()));
        let endpoint = require("QMS_S3_ENDPOINT")?;
        let region = require("QMS_S3_REGION")?;
        let bucket = require("QMS_S3_BUCKET")?;
        let access_key_id = require("QMS_S3_ACCESS_KEY_ID")?;
        let secret_access_key = require("QMS_S3_SECRET_ACCESS_KEY")?;
        let provider = env_string("QMS_S3_PROVIDER")
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_default();
        // Provider presets only fill defaults; an explicit env var always wins.
        let default_path_style = provider == "rustfs" || provider == "minio";
        let default_disable_chunked = provider == "aliyun-oss" || provider == "oss";
        let path_style = env_bool("QMS_S3_PATH_STYLE", default_path_style);
        let disable_chunked = env_bool("QMS_S3_DISABLE_CHUNKED", default_disable_chunked);
        let object_lock = env_bool("QMS_S3_OBJECT_LOCK", false);
        Ok(Self {
            endpoint,
            region,
            bucket,
            access_key_id,
            secret_access_key,
            path_style,
            disable_chunked,
            object_lock,
        })
    }
}

fn env_bool(name: &str, default: bool) -> bool {
    env_string(name)
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(default)
}

fn env_string(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn env_uuid(name: &str) -> Option<Uuid> {
    env_string(name).and_then(|value| Uuid::parse_str(value.trim()).ok())
}

fn default_object_store_root() -> std::path::PathBuf {
    env_string("QMS_OBJECT_STORE_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("omni-qms-object-store"))
}

fn validate_public_base_url(raw: &str) -> Result<(), ConfigError> {
    let parsed =
        url::Url::parse(raw).map_err(|_| ConfigError::Invalid("QMS_PUBLIC_BASE_URL".into()))?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || parsed.path() != "/"
    {
        return Err(ConfigError::Invalid("QMS_PUBLIC_BASE_URL".into()));
    }
    Ok(())
}

impl AppConfig {
    /// Reads the configuration from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        let database_url = env_string("QMS_DATABASE_URL")
            .ok_or_else(|| ConfigError::Missing("QMS_DATABASE_URL".into()))?;
        let env = env_string("QMS_APP_ENV")
            .and_then(|value| AppEnv::parse(&value))
            .ok_or_else(|| ConfigError::Invalid("QMS_APP_ENV".into()))?;

        let mut config = Self::build(env, database_url);
        validate_public_base_url(&config.public_base_url)?;
        if let Some(raw) = env_string("QMS_DEFAULT_TENANT_ID") {
            config.default_tenant_id = Some(
                Uuid::parse_str(raw.trim())
                    .map_err(|_| ConfigError::Invalid("QMS_DEFAULT_TENANT_ID".into()))?,
            );
        }
        if let Some(ref key) = config.secret_encryption_key {
            crate::crypto::SecretCipher::from_base64(key)
                .map_err(|_| ConfigError::Invalid("QMS_SECRET_ENCRYPTION_KEY".into()))?;
        }
        config.object_store = ObjectStoreConfig::from_env()?;
        Ok(config)
    }

    /// Reads the configuration for the integration tests. The tests set every
    /// token themselves; nothing here is a production default.
    pub fn from_env_for_tests(database_url: &str) -> Self {
        let env = env_string("QMS_APP_ENV")
            .and_then(|value| AppEnv::parse(&value))
            .unwrap_or(AppEnv::Test);
        Self::build(env, database_url.to_string())
    }

    /// Production mode: no agent token, no source-system token and no seeded
    /// demo credentials.
    pub fn production(database_url: &str) -> Self {
        Self {
            env: AppEnv::Production,
            database_url: database_url.to_string(),
            agent_token: None,
            agent_actor_id: None,
            agent_tenant_id: None,
            source_token: None,
            source_actor_id: None,
            source_tenant_id: None,
            source_b_token: None,
            source_b_actor_id: None,
            source_b_tenant_id: None,
            session_ttl_seconds: 3600,
            allow_seeded_demo: false,
            public_base_url: "http://localhost:8080".to_string(),
            default_tenant_id: None,
            secret_encryption_key: None,
            object_store: ObjectStoreConfig::Filesystem {
                root: default_object_store_root(),
            },
        }
    }

    fn build(env: AppEnv, database_url: String) -> Self {
        let session_ttl_seconds = env_string("QMS_SESSION_TTL_SECONDS")
            .and_then(|value| value.trim().parse::<i64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(3600);
        let public_base_url = env_string("QMS_PUBLIC_BASE_URL")
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "http://localhost:8080".to_string());

        Self {
            env,
            database_url,
            agent_token: env_string("QMS_AGENT_TOKEN"),
            agent_actor_id: env_uuid("QMS_AGENT_ACTOR_ID"),
            agent_tenant_id: env_uuid("QMS_AGENT_TENANT_ID"),
            source_token: env_string("QMS_SOURCE_TOKEN"),
            source_actor_id: env_uuid("QMS_SOURCE_ACTOR_ID"),
            source_tenant_id: env_uuid("QMS_SOURCE_TENANT_ID"),
            source_b_token: env_string("QMS_SOURCE_B_TOKEN"),
            source_b_actor_id: env_uuid("QMS_SOURCE_B_ACTOR_ID"),
            source_b_tenant_id: env_uuid("QMS_SOURCE_B_TENANT_ID"),
            session_ttl_seconds,
            allow_seeded_demo: env != AppEnv::Production,
            public_base_url,
            default_tenant_id: env_uuid("QMS_DEFAULT_TENANT_ID"),
            secret_encryption_key: env_string("QMS_SECRET_ENCRYPTION_KEY"),
            object_store: ObjectStoreConfig::Filesystem {
                root: default_object_store_root(),
            },
        }
    }

    pub fn is_production(&self) -> bool {
        self.env == AppEnv::Production
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Env vars are process-global; serialise every test that touches them.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn public_base_url_requires_an_http_origin_without_credentials_or_suffixes() {
        for raw in [
            "file:///tmp",
            "https://user:password@example.test",
            "https://example.test/subpath",
            "https://example.test?next=/",
            "https://example.test/#/",
            "not a URL",
        ] {
            assert!(validate_public_base_url(raw).is_err(), "{raw}");
        }
        assert!(validate_public_base_url("https://qms.example.test").is_ok());
        assert!(validate_public_base_url("http://localhost:38080").is_ok());
    }

    const S3_VARS: [&str; 9] = [
        "QMS_OBJECT_STORE_BACKEND",
        "QMS_S3_ENDPOINT",
        "QMS_S3_REGION",
        "QMS_S3_BUCKET",
        "QMS_S3_ACCESS_KEY_ID",
        "QMS_S3_SECRET_ACCESS_KEY",
        "QMS_S3_PROVIDER",
        "QMS_S3_PATH_STYLE",
        "QMS_S3_DISABLE_CHUNKED",
    ];

    fn clear_s3_env() {
        for name in S3_VARS {
            std::env::remove_var(name);
        }
    }

    fn set_full_s3_env() {
        std::env::set_var("QMS_OBJECT_STORE_BACKEND", "s3");
        std::env::set_var("QMS_S3_ENDPOINT", "https://s3.example.test");
        std::env::set_var("QMS_S3_REGION", "cn-hangzhou");
        std::env::set_var("QMS_S3_BUCKET", "qms-evidence");
        std::env::set_var("QMS_S3_ACCESS_KEY_ID", "ak-test");
        std::env::set_var("QMS_S3_SECRET_ACCESS_KEY", "sk-test");
    }

    #[test]
    fn default_backend_is_filesystem() {
        let _guard = ENV_LOCK.lock().unwrap();
        clear_s3_env();
        match ObjectStoreConfig::from_env().unwrap() {
            ObjectStoreConfig::Filesystem { .. } => {}
            other => panic!("expected filesystem, got {other:?}"),
        }
    }

    #[test]
    fn unknown_backend_is_invalid() {
        let _guard = ENV_LOCK.lock().unwrap();
        clear_s3_env();
        std::env::set_var("QMS_OBJECT_STORE_BACKEND", "gcs");
        let err = ObjectStoreConfig::from_env().unwrap_err();
        assert!(matches!(err, ConfigError::Invalid(_)));
        clear_s3_env();
    }

    #[test]
    fn s3_requires_credentials() {
        let _guard = ENV_LOCK.lock().unwrap();
        clear_s3_env();
        std::env::set_var("QMS_OBJECT_STORE_BACKEND", "s3");
        let err = ObjectStoreConfig::from_env().unwrap_err();
        assert!(matches!(err, ConfigError::Missing(_)));
        clear_s3_env();
    }

    #[test]
    fn rustfs_preset_uses_path_style() {
        let _guard = ENV_LOCK.lock().unwrap();
        clear_s3_env();
        set_full_s3_env();
        std::env::set_var("QMS_S3_PROVIDER", "rustfs");
        let ObjectStoreConfig::S3(cfg) = ObjectStoreConfig::from_env().unwrap() else {
            panic!("expected s3");
        };
        assert!(cfg.path_style);
        assert!(!cfg.disable_chunked);
        clear_s3_env();
    }

    #[test]
    fn aliyun_oss_preset_disables_chunked() {
        let _guard = ENV_LOCK.lock().unwrap();
        clear_s3_env();
        set_full_s3_env();
        std::env::set_var("QMS_S3_PROVIDER", "aliyun-oss");
        let ObjectStoreConfig::S3(cfg) = ObjectStoreConfig::from_env().unwrap() else {
            panic!("expected s3");
        };
        assert!(cfg.disable_chunked);
        assert!(!cfg.path_style);
        clear_s3_env();
    }

    #[test]
    fn explicit_flag_overrides_provider_preset() {
        let _guard = ENV_LOCK.lock().unwrap();
        clear_s3_env();
        set_full_s3_env();
        std::env::set_var("QMS_S3_PROVIDER", "rustfs");
        std::env::set_var("QMS_S3_PATH_STYLE", "false");
        let ObjectStoreConfig::S3(cfg) = ObjectStoreConfig::from_env().unwrap() else {
            panic!("expected s3");
        };
        assert!(!cfg.path_style);
        clear_s3_env();
    }
}
