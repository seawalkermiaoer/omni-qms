//! Final plan section 5 and gate 4: the site scope of an actor is tenant
//! configuration that only a tenant-wide human authority may change, and every
//! change and every refusal is recorded on the audit chain.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use serde_json::Value;
use sqlx::Row;

async fn create_at_site(app: &TestApp, record_id: &str, site: &str) -> Value {
    let (status, body) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": site,
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "cfu_per_25g",
                "payload": {"record_category": "LIMS_RESULT"},
                "sync_run_id": "SYNC-SCOPE-ADMIN",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body
}

async fn set_scope(
    app: &TestApp,
    token: &str,
    actor_id: &str,
    scope: Value,
    reason: &str,
) -> (StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/actors/{actor_id}/site-scope"))
            .token(token)
            .idem(&idem_key())
            .body(json!({ "site_scope": scope, "reason": reason, "dry_run": false })),
    )
    .await
}

async fn audit_count(app: &TestApp, action: &str) -> i64 {
    let row = sqlx::query("SELECT count(*) AS n FROM audit_records WHERE action = $1")
        .bind(action)
        .fetch_one(&app.admin_pool)
        .await
        .expect("count audit records");
    row.get::<i64, _>("n")
}

fn sites_of(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["site_id"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test]
async fn the_tenant_quality_authority_may_scope_an_actor_and_the_change_is_audited() {
    let app = create_app().await;
    create_at_site(&app, "SRC-ADMIN-A", "SITE-A").await;
    create_at_site(&app, "SRC-ADMIN-B", "SITE-B").await;

    let director = director_token(&app).await;
    let qa = qa_token(&app).await;
    let qa_id = QA_ACTOR_ID.to_string();

    let (status, body) = set_scope(
        &app,
        &director,
        &qa_id,
        json!(["SITE-A"]),
        "the QA manager covers one site only",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["site_scope"], json!(["SITE-A"]));
    assert_eq!(audit_count(&app, "ACTOR_SITE_SCOPE_SET").await, 1);

    let (status, body) = send(
        &app,
        Req::get("/api/v1/source-records?limit=200").token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        sites_of(&body).iter().all(|site| site == "SITE-A"),
        "the scoped actor must only see its own site: {body}"
    );

    // Widening it back to the whole tenant is the same audited operation.
    let (status, body) = set_scope(
        &app,
        &director,
        &qa_id,
        json!([]),
        "the QA manager covers the whole tenant again",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["site_scope"], json!([]));
    assert_eq!(audit_count(&app, "ACTOR_SITE_SCOPE_SET").await, 2);

    let (status, body) = send(
        &app,
        Req::get("/api/v1/source-records?limit=200").token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(sites_of(&body).contains(&"SITE-B".to_string()), "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn only_a_human_tenant_wide_authority_may_configure_a_site_scope() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let qa = qa_token(&app).await;
    let qa_id = QA_ACTOR_ID.to_string();

    // A QA manager is a human signer but not the tenant authority.
    let (status, body) = set_scope(&app, &qa, &qa_id, json!(["SITE-A"]), "self service").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SITE_SCOPE_ADMIN_ONLY");

    for token in [AGENT_TOKEN, SOURCE_TOKEN] {
        let (status, body) = set_scope(&app, token, &qa_id, json!(["SITE-A"]), "machine").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(error_code(&body), "SITE_SCOPE_HUMAN_ONLY");
    }

    // The authority may not narrow or widen itself.
    let (status, body) = set_scope(
        &app,
        &director,
        &DIRECTOR_ACTOR_ID.to_string(),
        json!(["SITE-A"]),
        "my own scope",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SITE_SCOPE_SELF_CHANGE_REFUSED");

    // An unknown actor is not a silent success.
    let (status, body) = set_scope(
        &app,
        &director,
        "99999999-9999-9999-9999-999999999999",
        json!(["SITE-A"]),
        "nobody",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "ACTOR_NOT_FOUND");

    // A dry run previews and records nothing.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/actors/{qa_id}/site-scope"))
            .token(&director)
            .idem(&idem_key())
            .body(json!({
                "site_scope": ["SITE-A"],
                "reason": "preview only",
                "dry_run": true
            })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["dry_run"], json!(true));
    assert_eq!(audit_count(&app, "ACTOR_SITE_SCOPE_SET").await, 0);

    // Every refusal is on the chain.
    assert_eq!(audit_count(&app, "SECURITY_SITE_SCOPE_REJECTED").await, 4);

    // A reason is mandatory and an empty site is refused.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/actors/{qa_id}/site-scope"))
            .token(&director)
            .idem(&idem_key())
            .body(json!({ "site_scope": ["SITE-A"], "reason": "   ", "dry_run": false })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/actors/{qa_id}/site-scope"))
            .token(&director)
            .idem(&idem_key())
            .body(json!({ "site_scope": ["  "], "reason": "blank site", "dry_run": false })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_site_scoped_authority_may_not_configure_any_scope() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let qa_id = QA_ACTOR_ID.to_string();

    sqlx::query("UPDATE actors SET site_scope = $1 WHERE id = $2")
        .bind(vec!["SITE-A".to_string()])
        .bind(DIRECTOR_ACTOR_ID)
        .execute(&app.admin_pool)
        .await
        .expect("scope the authority");

    let (status, body) = set_scope(&app, &director, &qa_id, json!(["SITE-A"]), "delegated").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SITE_SCOPE_CALLER_SCOPED");
    assert_eq!(audit_count(&app, "ACTOR_SITE_SCOPE_SET").await, 0);

    app.cleanup().await;
}
