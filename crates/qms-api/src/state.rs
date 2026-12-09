//! Shared application state.

use std::sync::Arc;

use sqlx::PgPool;

use crate::config::AppConfig;
use crate::storage::{build_backend, ObjectBackend};

/// Everything the router needs.
#[derive(Clone)]
pub struct AppState {
    config: Arc<AppConfig>,
    pool: PgPool,
    objects: Arc<dyn ObjectBackend>,
}

impl AppState {
    pub fn new(config: AppConfig, pool: PgPool) -> Self {
        let objects = build_backend(&config.object_store)
            .expect("object store backend must be buildable from validated configuration");
        Self {
            config: Arc::new(config),
            pool,
            objects,
        }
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
}
