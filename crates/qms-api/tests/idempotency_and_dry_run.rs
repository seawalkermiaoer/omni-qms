//! Real PostgreSQL tests: idempotency and dry-run semantics.
//!
//! Final plan section 3: idempotency keys are scoped to tenant and source
//! event; the same key with the same payload may be replayed, the same key
//! with a different payload is rejected and alarmed.

mod common;

use common::*;
use serde_json::json;

fn source_payload() -> serde_json::Value {
    json!({
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": "ABNORMAL",
        "value": 42
    })
}

fn source_body(record_id: &str) -> serde_json::Value {
    json!({
        "source_system": "LIMS",
        "source_record_id": record_id,
        "source_version": "1",
        "site_id": "SITE-A",
        "occurred_at": "2026-12-01T08:00:00Z",
        "unit": "cfu_per_25g",
        "payload": source_payload(),
        "sync_run_id": "SYNC-TEST-001",
        "object_type": "QUALITY_EVENT",
        "dry_run": false
    })
}

#[tokio::test]
async fn same_key_and_same_payload_is_replayed_without_a_second_write() {
    let app = create_app().await;
    let key = idem_key();
    let body = source_body("LIMS-IDEM-0001");

    let (status1, first) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(body.clone()),
    )
    .await;
    assert_eq!(status1, axum::http::StatusCode::CREATED, "{first}");

    let (status2, second) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(body.clone()),
    )
    .await;
    assert_eq!(status2, axum::http::StatusCode::CREATED, "{second}");
    assert_eq!(
        first["id"], second["id"],
        "replay must return the same record"
    );
    assert_eq!(first["version"], second["version"]);

    // Only one row exists.
    let (status, list) = send(&app, Req::get("/api/v1/source-records").token(SOURCE_TOKEN)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{list}");
    let matching = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|r| r["source_record_id"] == "LIMS-IDEM-0001")
        .count();
    assert_eq!(
        matching, 1,
        "idempotent replay must not create a second record"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn same_key_with_a_different_payload_is_rejected_with_409() {
    let app = create_app().await;
    let key = idem_key();

    let (status1, first) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(source_body("LIMS-IDEM-0002")),
    )
    .await;
    assert_eq!(status1, axum::http::StatusCode::CREATED, "{first}");

    let mut different = source_body("LIMS-IDEM-0002");
    different["payload"]["value"] = json!(43);

    let (status2, body) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(different),
    )
    .await;
    assert_eq!(status2, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "IDEMPOTENCY_KEY_CONFLICT");
    assert_error_shape(&body);
    assert!(body["details"]["existing_fingerprint"].is_string());
    assert!(body["details"]["incoming_fingerprint"].is_string());

    app.cleanup().await;
}

#[tokio::test]
async fn a_key_reused_for_another_source_event_is_rejected_and_alarmed() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let key = idem_key();

    let (status, first) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(source_body("LIMS-SCOPE-0001")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{first}");

    let (status, body) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(source_body("LIMS-SCOPE-0002")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "IDEMPOTENCY_KEY_CONFLICT");
    assert_eq!(
        body["details"]["existing_source_event_scope"],
        "LIMS:LIMS-SCOPE-0001"
    );
    assert_eq!(
        body["details"]["source_event_scope"],
        "LIMS:LIMS-SCOPE-0002"
    );

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");
    let alarm = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|entry| entry["action"] == "SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH")
        .unwrap_or_else(|| {
            panic!("a reused key with a different payload must raise an alarm: {audit}")
        });
    assert_eq!(alarm["category"], "SECURITY");
    assert_eq!(alarm["payload"]["idempotency_key"], key);
    assert_eq!(alarm["payload"]["path"], "/api/v1/source-records");
    assert_eq!(
        alarm["payload"]["existing_source_event_scope"],
        "LIMS:LIMS-SCOPE-0001"
    );
    assert_eq!(
        alarm["payload"]["source_event_scope"],
        "LIMS:LIMS-SCOPE-0002"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_replayed_request_raises_no_alarm() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let key = idem_key();
    let body = source_body("LIMS-SCOPE-0003");

    let (status, first) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(body.clone()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{first}");

    let (status, replay) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(body),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{replay}");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");
    assert!(
        !audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|entry| entry["action"] == "SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH"),
        "a faithful replay is not an alarm: {audit}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn idempotency_keys_are_scoped_per_tenant() {
    let app = create_app().await;
    let key = idem_key();
    let token_a = qa_token(&app).await;
    let token_b = tenant_b_token(&app).await;
    for (token, scope) in [
        (&token_a, "TENANT-A-IDEMPOTENCY"),
        (&token_b, "TENANT-B-IDEMPOTENCY"),
    ] {
        let (status, body) = send(
            &app,
            Req::post("/api/v1/recalls")
                .token(token)
                .idem(&key)
                .body(json!({
                    "recall_level": "LEVEL_2", "scope": scope,
                    "started_at": "2026-12-01T08:00:00Z", "dry_run": false,
                })),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }
    let rows: Vec<(uuid::Uuid, String)> = sqlx::query_as(
        "SELECT tenant_id, key FROM idempotency_keys WHERE key = $1 ORDER BY tenant_id",
    )
    .bind(&key)
    .fetch_all(&app.admin_pool)
    .await
    .unwrap();
    assert_eq!(rows, vec![(TENANT_A, key.clone()), (TENANT_B, key)]);

    app.cleanup().await;
}

#[tokio::test]
async fn dry_run_creates_no_rows_and_no_audit_records() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, before_audit) =
        send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let before_count = before_audit["items"].as_array().unwrap().len();

    let mut body = source_body("LIMS-DRY-0001");
    body["dry_run"] = json!(true);

    let (status, preview) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{preview}");
    assert_eq!(preview["dry_run"], json!(true));
    assert!(preview["payload_hash"].is_string());

    let (status, list) = send(&app, Req::get("/api/v1/source-records").token(SOURCE_TOKEN)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(
        !list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["source_record_id"] == "LIMS-DRY-0001"),
        "dry run must not persist a source record: {list}"
    );

    let (status, after_audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let after_count = after_audit["items"].as_array().unwrap().len();
    assert_eq!(
        before_count, after_count,
        "dry run must not append audit records"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn dry_run_does_not_consume_the_idempotency_key() {
    let app = create_app().await;
    let key = idem_key();

    let mut dry = source_body("LIMS-DRY-0002");
    dry["dry_run"] = json!(true);
    let (status, _) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(dry),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);

    let (status, created) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(source_body("LIMS-DRY-0002")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");

    app.cleanup().await;
}

#[tokio::test]
async fn dry_run_on_a_human_write_preview_returns_the_planned_result() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, preview) = send(
        &app,
        Req::post("/api/v1/recalls")
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "recall_level": "LEVEL_2",
                "scope": "LOT-DRY-0001",
                "started_at": "2026-12-05T00:00:00Z",
                "dry_run": true
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{preview}");
    assert_eq!(preview["dry_run"], json!(true));

    let (status, list) = send(&app, Req::get("/api/v1/recalls").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(
        list["items"].as_array().unwrap().len(),
        0,
        "dry run must not create a recall"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn validation_errors_use_the_consistent_error_envelope() {
    let app = create_app().await;

    let mut body = source_body("LIMS-BAD-0001");
    body["source_system"] = json!("");

    let (status, error) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{error}"
    );
    assert_error_shape(&error);
    assert_eq!(error_code(&error), "VALIDATION_FAILED");

    app.cleanup().await;
}
