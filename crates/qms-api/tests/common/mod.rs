//! Shared harness for the real-PostgreSQL integration tests.
//!
//! Every test creates its own isolated database, applies the real migrations,
//! seeds clearly synthetic development data and drives the real Axum router.
//! No in-memory substitutes are used anywhere.

#![allow(dead_code)]

use std::sync::OnceLock;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use qms_api::config::AppConfig;
use qms_api::seed::{seed, SeedOptions};
use qms_api::state::AppState;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

pub const TENANT_A: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);
pub const TENANT_B: Uuid = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
pub const COMPANY_A: &str = "Synthetic Tenant A (development only)";
pub const COMPANY_B: &str = "Synthetic Tenant B (development only)";

pub const QA_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0001);
pub const AGENT_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0002);
pub const SOURCE_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0003);
pub const SOURCE_B_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0006);
pub const DIRECTOR_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0004);
pub const TENANT_B_ACTOR_ID: Uuid = Uuid::from_u128(0xbbbb_0000_0000_0000_0000_0000_0000_0001);

pub const QA_EMAIL: &str = "qa@example.test";
pub const QA_PASSWORD: &str = "QaPass123!";
pub const DIRECTOR_EMAIL: &str = "director@example.test";
pub const DIRECTOR_PASSWORD: &str = "Director456!";
pub const OPERATOR_EMAIL: &str = "operator@example.test";
pub const OPERATOR_PASSWORD: &str = "Operator789!";
pub const OPERATOR_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0005);

/// Seeded synthetic controlled documents (tenant A unless noted).
pub const DOC_EFFECTIVE_ID: Uuid = Uuid::from_u128(0xdddd_0000_0000_0000_0000_0000_0000_0001);
pub const DOC_SUPERSEDED_ID: Uuid = Uuid::from_u128(0xdddd_0000_0000_0000_0000_0000_0000_0002);
pub const DOC_DRAFT_ID: Uuid = Uuid::from_u128(0xdddd_0000_0000_0000_0000_0000_0000_0003);
pub const DOC_TENANT_B_ID: Uuid = Uuid::from_u128(0xeeee_0000_0000_0000_0000_0000_0000_0001);

pub const AGENT_TOKEN: &str = "test-agent-token-000000000001";
pub const SOURCE_TOKEN: &str = "test-source-token-000000000001";
pub const SOURCE_B_TOKEN: &str = "test-source-b-token-00000000001";

pub const APP_ROLE: &str = "qms_app";

static ENV_INIT: OnceLock<()> = OnceLock::new();

/// Test-only environment. Values are set by the tests themselves; nothing here
/// is a production default.
pub fn init_env() {
    ENV_INIT.get_or_init(|| {
        std::env::set_var("QMS_APP_ENV", "test");
        std::env::set_var("QMS_AGENT_TOKEN", AGENT_TOKEN);
        std::env::set_var("QMS_AGENT_ACTOR_ID", AGENT_ACTOR_ID.to_string());
        std::env::set_var("QMS_AGENT_TENANT_ID", TENANT_A.to_string());
        std::env::set_var("QMS_SOURCE_TOKEN", SOURCE_TOKEN);
        std::env::set_var("QMS_SOURCE_ACTOR_ID", SOURCE_ACTOR_ID.to_string());
        std::env::set_var("QMS_SOURCE_TENANT_ID", TENANT_A.to_string());
        std::env::set_var("QMS_SOURCE_B_TOKEN", SOURCE_B_TOKEN);
        std::env::set_var("QMS_SOURCE_B_ACTOR_ID", SOURCE_B_ACTOR_ID.to_string());
        std::env::set_var("QMS_SOURCE_B_TENANT_ID", TENANT_A.to_string());
        std::env::set_var("QMS_SESSION_TTL_SECONDS", "3600");
    });
}

pub fn admin_url() -> String {
    std::env::var("QMS_TEST_ADMIN_URL").unwrap_or_else(|_| {
        panic!("QMS_TEST_ADMIN_URL must point at a PostgreSQL superuser database")
    })
}

pub fn replace_database(base: &str, database: &str) -> String {
    let mut parsed = url::Url::parse(base).expect("valid admin url");
    parsed.set_path(&format!("/{database}"));
    parsed.to_string()
}

pub struct TestApp {
    pub router: Router,
    pub admin_pool: PgPool,
    pub app_pool: PgPool,
    pub database: String,
    pub app_url: String,
    pub object_store_root: std::path::PathBuf,
}

impl TestApp {
    pub fn app_pool_connect_string(&self) -> String {
        self.app_url.clone()
    }

    pub async fn cleanup(&self) {
        self.admin_pool.close().await;
        self.app_pool.close().await;
        let _ = std::fs::remove_dir_all(&self.object_store_root);
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect(&admin_url())
            .await
            .expect("reconnect admin");
        let _ = admin
            .execute(format!("DROP DATABASE IF EXISTS \"{}\" WITH (FORCE)", self.database).as_str())
            .await;
        admin.close().await;
    }
}

async fn ensure_roles(admin: &PgPool) {
    admin
        .execute(
            format!(
                // Test binaries run in parallel and share one cluster, so the
                // check-then-create must be serialised or two sessions race on
                // the pg_authid unique index.
                "DO $$ BEGIN
                   PERFORM pg_advisory_xact_lock(hashtext('qms_app_role'));
                   IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{APP_ROLE}') THEN
                     CREATE ROLE {APP_ROLE} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
                   END IF;
                 END $$;"
            )
            .as_str(),
        )
        .await
        .expect("create app role");
}

pub async fn create_app() -> TestApp {
    init_env();
    let database = format!("qms_it_{}", Uuid::new_v4().simple());
    let base = admin_url();

    let bootstrap = PgPoolOptions::new()
        .max_connections(1)
        .connect(&base)
        .await
        .expect("connect admin");
    ensure_roles(&bootstrap).await;
    bootstrap
        .execute(format!("CREATE DATABASE \"{database}\"").as_str())
        .await
        .expect("create test database");
    bootstrap.close().await;

    let db_admin_url = replace_database(&base, &database);
    let admin_pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&db_admin_url)
        .await
        .expect("connect test database as admin");

    sqlx::migrate!("../../migrations")
        .run(&admin_pool)
        .await
        .expect("apply migrations");

    seed(
        &admin_pool,
        &SeedOptions {
            tenant_a: TENANT_A,
            tenant_b: TENANT_B,
            qa_actor_id: QA_ACTOR_ID,
            agent_actor_id: AGENT_ACTOR_ID,
            source_actor_id: SOURCE_ACTOR_ID,
            source_b_actor_id: SOURCE_B_ACTOR_ID,
            source_b_systems: vec![
                "LMS".to_string(),
                "HR".to_string(),
                "ERP".to_string(),
                "OA".to_string(),
                "DMS".to_string(),
            ],
            director_actor_id: DIRECTOR_ACTOR_ID,
            operator_actor_id: OPERATOR_ACTOR_ID,
            operator_email: OPERATOR_EMAIL.to_string(),
            operator_password: OPERATOR_PASSWORD.to_string(),
            tenant_b_actor_id: TENANT_B_ACTOR_ID,
            qa_email: QA_EMAIL.to_string(),
            qa_password: QA_PASSWORD.to_string(),
            director_email: DIRECTOR_EMAIL.to_string(),
            director_password: DIRECTOR_PASSWORD.to_string(),
            tenant_b_email: "qa-b@example.test".to_string(),
            tenant_b_password: "QaPass456!".to_string(),
            source_systems: vec!["LIMS".to_string(), "WMS".to_string(), "MES".to_string()],
        },
    )
    .await
    .expect("seed development data");

    let app_url = replace_database(&base, &database);
    let mut app_parsed = url::Url::parse(&app_url).expect("app url");
    app_parsed
        .set_username(APP_ROLE)
        .expect("set app role username");
    if app_parsed.password().is_some() {
        app_parsed.set_password(None).expect("clear password");
    }
    let app_pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(app_parsed.as_str())
        .await
        .expect("connect as app role");

    let mut config = AppConfig::from_env_for_tests(app_parsed.as_str());
    let object_store_root = std::env::temp_dir().join(format!("qms-objects-{database}"));
    config.object_store = qms_api::config::ObjectStoreConfig::Filesystem {
        root: object_store_root.clone(),
    };
    let state = AppState::new(config, app_pool.clone());
    let router = qms_api::build_router(state);

    TestApp {
        router,
        admin_pool,
        app_pool,
        database,
        app_url: app_parsed.to_string(),
        object_store_root,
    }
}

/// Builds the real router against a database that already exists.
///
/// The restore tests use this to boot the application against a database that
/// was restored from a backup, so every later assertion runs through the same
/// routes, authorization and row level security as a live deployment.
pub async fn app_for_database(database: &str, object_store_root: std::path::PathBuf) -> TestApp {
    init_env();
    let base = admin_url();
    let db_admin_url = replace_database(&base, database);
    let admin_pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(&db_admin_url)
        .await
        .expect("connect existing database as admin");

    let mut app_parsed = url::Url::parse(&db_admin_url).expect("valid app url");
    app_parsed
        .set_username(APP_ROLE)
        .expect("set app role username");
    if app_parsed.password().is_some() {
        app_parsed.set_password(None).expect("clear password");
    }
    let app_pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(app_parsed.as_str())
        .await
        .expect("connect existing database as app role");

    let mut config = AppConfig::from_env_for_tests(app_parsed.as_str());
    config.object_store = qms_api::config::ObjectStoreConfig::Filesystem {
        root: object_store_root.clone(),
    };
    let state = AppState::new(config, app_pool.clone());
    let router = qms_api::build_router(state);

    TestApp {
        router,
        admin_pool,
        app_pool,
        database: database.to_string(),
        app_url: app_parsed.to_string(),
        object_store_root,
    }
}

// ------------------------------------------------------------ request helpers

pub struct Req {
    pub method: Method,
    pub uri: String,
    pub token: Option<String>,
    pub idempotency_key: Option<String>,
    pub if_match: Option<String>,
    pub extra_headers: Vec<(String, String)>,
    pub body: Option<Value>,
}

impl Req {
    pub fn new(method: Method, uri: &str) -> Self {
        Self {
            method: method.clone(),
            uri: uri.to_string(),
            token: None,
            idempotency_key: None,
            if_match: None,
            extra_headers: vec![],
            body: None,
        }
    }

    pub fn get(uri: &str) -> Self {
        Self::new(Method::GET, uri)
    }

    pub fn post(uri: &str) -> Self {
        Self::new(Method::POST, uri)
    }

    pub fn patch(uri: &str) -> Self {
        Self::new(Method::PATCH, uri)
    }

    pub fn put(uri: &str) -> Self {
        Self::new(Method::PUT, uri)
    }

    pub fn token(mut self, token: &str) -> Self {
        self.token = Some(token.to_string());
        self
    }

    pub fn idem(mut self, key: &str) -> Self {
        self.idempotency_key = Some(key.to_string());
        self
    }

    pub fn if_match(mut self, version: i64) -> Self {
        self.if_match = Some(format!("\"{version}\""));
        self
    }

    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.extra_headers
            .push((name.to_string(), value.to_string()));
        self
    }

    pub fn body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
}

pub async fn send(app: &TestApp, req: Req) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(req.method.clone())
        .uri(req.uri.clone());
    if let Some(token) = &req.token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = &req.idempotency_key {
        builder = builder.header("Idempotency-Key", key);
    }
    if let Some(if_match) = &req.if_match {
        builder = builder.header(header::IF_MATCH, if_match);
    }
    for (name, value) in &req.extra_headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let body = match &req.body {
        Some(value) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(value).expect("serialize body"))
        }
        None => Body::empty(),
    };

    let request = builder.body(body).expect("build request");
    let response = app
        .router
        .clone()
        .oneshot(request)
        .await
        .expect("router response");

    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .expect("read body");
    let text = String::from_utf8_lossy(&bytes).to_string();
    let value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or_else(|e| {
            panic!(
                "response for {} {} was not JSON ({e}): {text}",
                req.method, req.uri
            )
        })
    };
    (status, value)
}

pub fn idem_key() -> String {
    format!("idem-{}", Uuid::new_v4())
}

pub async fn login(app: &TestApp, email: &str, password: &str) -> String {
    let company_name = if email == "qa-b@example.test" {
        COMPANY_B
    } else {
        COMPANY_A
    };
    login_for_company(app, company_name, email, password).await
}

pub async fn login_for_company(
    app: &TestApp,
    company_name: &str,
    email: &str,
    password: &str,
) -> String {
    let (status, body) = send(
        app,
        Req::post("/api/v1/auth/login").body(json!({
            "company_name": company_name,
            "email": email,
            "password": password
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "login failed: {body}");
    body["token"].as_str().expect("token").to_string()
}

pub async fn qa_token(app: &TestApp) -> String {
    login(app, QA_EMAIL, QA_PASSWORD).await
}

pub async fn director_token(app: &TestApp) -> String {
    login(app, DIRECTOR_EMAIL, DIRECTOR_PASSWORD).await
}

pub async fn tenant_b_token(app: &TestApp) -> String {
    login_for_company(app, COMPANY_B, "qa-b@example.test", "QaPass456!").await
}

pub fn error_code(body: &Value) -> String {
    body["code"]
        .as_str()
        .unwrap_or("<missing code>")
        .to_string()
}

pub fn assert_error_shape(body: &Value) {
    assert!(body["code"].is_string(), "error must carry code: {body}");
    assert!(
        body["message"].is_string(),
        "error must carry message: {body}"
    );
    assert!(
        body.get("details").is_some(),
        "error must carry details: {body}"
    );
    assert!(
        body["request_id"].is_string(),
        "error must carry request_id: {body}"
    );
}

/// Creates a source record through the real source-system token.
pub async fn create_source_record(app: &TestApp, record_id: &str, payload: Value) -> Value {
    let (status, body) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "cfu_per_25g",
                "payload": payload,
                "sync_run_id": "SYNC-TEST-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "source record create failed: {body}"
    );
    body
}
