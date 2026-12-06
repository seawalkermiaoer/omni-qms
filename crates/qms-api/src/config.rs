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
    /// Root of the content-addressed object store that holds attachment bytes.
    pub object_store_root: std::path::PathBuf,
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

impl AppConfig {
    /// Reads the configuration from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        let database_url = env_string("QMS_DATABASE_URL")
            .ok_or_else(|| ConfigError::Missing("QMS_DATABASE_URL".into()))?;
        let env = env_string("QMS_APP_ENV")
            .and_then(|value| AppEnv::parse(&value))
            .ok_or_else(|| ConfigError::Invalid("QMS_APP_ENV".into()))?;

        Ok(Self::build(env, database_url))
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
            object_store_root: default_object_store_root(),
        }
    }

    fn build(env: AppEnv, database_url: String) -> Self {
        let session_ttl_seconds = env_string("QMS_SESSION_TTL_SECONDS")
            .and_then(|value| value.trim().parse::<i64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(3600);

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
            object_store_root: default_object_store_root(),
        }
    }

    pub fn is_production(&self) -> bool {
        self.env == AppEnv::Production
    }
}
