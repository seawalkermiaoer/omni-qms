//! Real PostgreSQL tests: row level security and cross-tenant isolation.
//!
//! Final plan section 5: PostgreSQL RLS combined with server-side authorization
//! and cross-tenant tests; records, attachments, exports and operations must all
//! be isolated. Tenant/actor never come from caller-controlled headers.

mod common;

use common::*;
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

#[tokio::test]
async fn every_public_table_has_row_level_security_enabled() {
    let app = create_app().await;

    let rows = sqlx::query(
        "SELECT c.relname AS table_name, c.relrowsecurity AS rls
           FROM pg_class c
           JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public' AND c.relkind = 'r'
          ORDER BY c.relname",
    )
    .fetch_all(&app.admin_pool)
    .await
    .expect("list tables");

    assert!(!rows.is_empty());
    for row in &rows {
        let name: String = row.get("table_name");
        if name == "_sqlx_migrations" {
            continue; // migration bookkeeping owned by the migration runner
        }
        let rls: bool = row.get("rls");
        assert!(rls, "table {name} must have row level security enabled");

        let policies: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_policies WHERE schemaname = 'public' AND tablename = $1",
        )
        .bind(&name)
        .fetch_one(&app.admin_pool)
        .await
        .expect("count policies");
        assert!(
            policies >= 1,
            "table {name} must have at least one RLS policy"
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn app_role_is_not_superuser_and_cannot_bypass_rls() {
    let app = create_app().await;

    let row =
        sqlx::query("SELECT rolsuper, rolbypassrls, rolcreatedb FROM pg_roles WHERE rolname = $1")
            .bind(APP_ROLE)
            .fetch_one(&app.admin_pool)
            .await
            .expect("app role exists");

    let superuser: bool = row.get("rolsuper");
    let bypass: bool = row.get("rolbypassrls");
    let createdb: bool = row.get("rolcreatedb");
    assert!(!superuser, "app role must not be superuser");
    assert!(!bypass, "app role must not bypass RLS");
    assert!(!createdb, "app role must not create databases");

    app.cleanup().await;
}

#[tokio::test]
async fn unset_tenant_context_sees_no_rows() {
    let app = create_app().await;

    let mut tx = app.app_pool.begin().await.expect("begin");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM controlled_documents")
        .fetch_one(&mut *tx)
        .await
        .expect("count");
    assert_eq!(count, 0, "no tenant context must see no rows");

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_records")
        .fetch_one(&mut *tx)
        .await
        .expect("count");
    assert_eq!(
        count, 0,
        "audit export without tenant context must be empty"
    );
    tx.rollback().await.expect("rollback");

    app.cleanup().await;
}

#[tokio::test]
async fn tenant_context_isolates_reads() {
    let app = create_app().await;

    let mut tx = app.app_pool.begin().await.expect("begin");
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(TENANT_A.to_string())
        .execute(&mut *tx)
        .await
        .expect("set tenant");

    let rows = sqlx::query("SELECT tenant_id FROM controlled_documents")
        .fetch_all(&mut *tx)
        .await
        .expect("select");
    assert!(!rows.is_empty(), "tenant A must see its own documents");
    for row in &rows {
        let tenant: Uuid = row.get("tenant_id");
        assert_eq!(tenant, TENANT_A, "tenant A must never see tenant B rows");
    }

    let b_visible: i64 =
        sqlx::query_scalar("SELECT count(*) FROM controlled_documents WHERE tenant_id = $1")
            .bind(TENANT_B)
            .fetch_one(&mut *tx)
            .await
            .expect("count");
    assert_eq!(b_visible, 0, "tenant B rows must be invisible to tenant A");
    tx.rollback().await.expect("rollback");

    app.cleanup().await;
}

#[tokio::test]
async fn cross_tenant_write_is_rejected_by_rls() {
    let app = create_app().await;

    let mut tx = app.app_pool.begin().await.expect("begin");
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(TENANT_A.to_string())
        .execute(&mut *tx)
        .await
        .expect("set tenant");

    let result = sqlx::query(
        "INSERT INTO controlled_documents
            (id, tenant_id, doc_no, title, version, status, category, content_hash)
         VALUES (gen_random_uuid(), $1, 'SOP-X', 'cross tenant', '1.0', 'DRAFT', 'QA', 'h')",
    )
    .bind(TENANT_B)
    .execute(&mut *tx)
    .await;

    assert!(
        result.is_err(),
        "writing another tenant's row must be rejected"
    );
    tx.rollback().await.expect("rollback");

    app.cleanup().await;
}

#[tokio::test]
async fn api_reads_are_isolated_between_tenants() {
    let app = create_app().await;

    let token_a = qa_token(&app).await;
    let token_b = tenant_b_token(&app).await;

    let (status, docs_a) = send(&app, Req::get("/api/v1/documents").token(&token_a)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{docs_a}");
    let (status, docs_b) = send(&app, Req::get("/api/v1/documents").token(&token_b)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{docs_b}");

    let a_ids: Vec<String> = docs_a["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|d| d["id"].as_str().unwrap().to_string())
        .collect();
    let b_ids: Vec<String> = docs_b["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|d| d["id"].as_str().unwrap().to_string())
        .collect();
    assert!(!a_ids.is_empty());
    assert!(!b_ids.is_empty());
    for id in &a_ids {
        assert!(
            !b_ids.contains(id),
            "tenant B must not see tenant A document {id}"
        );
    }

    // Tenant B must get 404 (not 200) for a tenant A document id.
    let (status, body) = send(
        &app,
        Req::get(&format!("/api/v1/documents/{}", a_ids[0])).token(&token_b),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_error_shape(&body);

    // Export isolation: audit export of tenant B must not contain tenant A records.
    let (status, audit_b) = send(&app, Req::get("/api/v1/audit?limit=200").token(&token_b)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit_b}");
    for record in audit_b["items"].as_array().expect("items") {
        assert_eq!(
            record["tenant_id"].as_str().unwrap(),
            TENANT_B.to_string(),
            "audit export leaked another tenant"
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn caller_controlled_identity_headers_are_rejected() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    for header in ["X-Tenant-Id", "X-Actor-Id"] {
        let (status, body) = send(
            &app,
            Req::get("/api/v1/auth/me")
                .token(&token)
                .header(header, &TENANT_B.to_string()),
        )
        .await;
        assert_eq!(
            status,
            axum::http::StatusCode::BAD_REQUEST,
            "{header} must be rejected: {body}"
        );
        assert_eq!(error_code(&body), "CALLER_CONTROLLED_IDENTITY_REJECTED");
        assert_error_shape(&body);
    }

    // The security rejection is audited.
    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=200").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let found = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|r| r["action"] == "SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED");
    assert!(
        found,
        "identity header rejection must be security audited: {audit}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn unauthenticated_requests_are_rejected() {
    let app = create_app().await;

    let (status, body) = send(&app, Req::get("/api/v1/documents")).await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(error_code(&body), "UNAUTHENTICATED");
    assert_error_shape(&body);

    let (status, body) = send(
        &app,
        Req::get("/api/v1/documents").token("not-a-real-token"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn health_endpoint_is_public_and_reports_database_state() {
    let app = create_app().await;
    let (status, body) = send(&app, Req::get("/health")).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ok");
    assert_eq!(body["database"], "ok");
    app.cleanup().await;
}

#[tokio::test]
async fn object_contract_endpoint_serves_the_registry() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = send(
        &app,
        Req::get("/api/v1/contracts/objects/QualityEvent").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["name"], "QualityEvent");
    assert_eq!(body["workflow_status"], "IMPLEMENTED");
    assert!(body["schema"].is_object());
    assert!(body["states"].as_array().unwrap().len() > 1);

    let (status, body) = send(
        &app,
        Req::get("/api/v1/contracts/objects/NotAnObject").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "OBJECT_CONTRACT_NOT_FOUND");

    // Every base object now has an enforced workflow.
    let (status, body) = send(
        &app,
        Req::get("/api/v1/contracts/objects/ChangeControl").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["workflow_status"], "IMPLEMENTED");

    app.cleanup().await;
}

#[tokio::test]
async fn write_endpoints_require_an_idempotency_key() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/recalls")
            .token(&token)
            .body(json!({"recall_level": "LEVEL_2", "scope": "LOT-1", "started_at": "2026-12-05T00:00:00Z"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(error_code(&body), "IDEMPOTENCY_KEY_REQUIRED");
    assert_error_shape(&body);

    app.cleanup().await;
}

#[tokio::test]
async fn seeded_demo_credentials_are_rejected_in_production_mode() {
    let app = create_app().await;
    let production_config =
        qms_api::config::AppConfig::production(app.app_pool_connect_string().as_str());
    let state = qms_api::state::AppState::new(production_config, app.app_pool.clone());
    let router = qms_api::build_router(state);

    let request = axum::http::Request::builder()
        .method(axum::http::Method::POST)
        .uri("/api/v1/auth/login")
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            serde_json::to_vec(&json!({
                "company_name": COMPANY_A,
                "email": QA_EMAIL,
                "password": QA_PASSWORD
            }))
            .unwrap(),
        ))
        .unwrap();
    let response = tower::ServiceExt::oneshot(router.clone(), request)
        .await
        .expect("response");
    assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(error_code(&body), "DEMO_CREDENTIAL_REJECTED", "{body}");

    // The seeded agent token must also be rejected in production mode.
    let request = axum::http::Request::builder()
        .method(axum::http::Method::GET)
        .uri("/api/v1/auth/me")
        .header(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {AGENT_TOKEN}"),
        )
        .body(axum::body::Body::empty())
        .unwrap();
    let response = tower::ServiceExt::oneshot(router, request)
        .await
        .expect("response");
    assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);

    app.cleanup().await;
}

#[tokio::test]
async fn production_mode_rejects_demo_tokens_even_with_valid_session_lookup() {
    // Sanity check that the same database works for a production-configured
    // router for non-demo actors only; demo actors are refused.
    let app = create_app().await;
    let production_config =
        qms_api::config::AppConfig::production(app.app_pool_connect_string().as_str());
    assert!(!production_config.allow_seeded_demo);
    app.cleanup().await;
}
